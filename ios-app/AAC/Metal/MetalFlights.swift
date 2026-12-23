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
        let gpuWindowMs: Double
        #if os(macOS)
        var offscreen = false
        #endif
    }

    struct Presentation: Sendable {
        let sequence: Int
        let time: Double
        let delay: Double
        let began: Double
        var skipped: Bool { time <= 0 }
    }

    private static let history = 16
    private var timings = [Timing]()
    private var stamps = [Double]()
    private var outcomes = [Presentation]()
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
    #if os(macOS)
    private(set) var invalidPresentations = 0
    #endif
    private(set) var presentedTime = 0.0
    private(set) var previousPresentedTime = 0.0

    var inFlight: Int { submitted - completed }
    var gpuMilliseconds: Double { (gpuEndTime - gpuStartTime) * 1000 }
    var presentationSamples: Int { presented + skipped }

    func completions(after sequence: Int) -> ArraySlice<Timing> {
        timings.suffix(max(0, gpuSamples - sequence))
    }

    func presentations(after sequence: Int) -> ArraySlice<Double> {
        stamps.suffix(max(0, presented - sequence))
    }

    func deliveries(after sequence: Int) -> ArraySlice<Presentation> {
        outcomes.suffix(max(0, presentationSamples - sequence))
    }

    mutating func recordSubmission() {
        submitted += 1
        peakInFlight = max(peakInFlight, inFlight)
    }

    mutating func recordBusy() {
        busy += 1
    }

    mutating func recordCompletion(start: Double, end: Double, error: String?, began: Double = 0, deadline: Double = 0,
                                   offscreen: Bool = false) {
        completed += 1
        if let error {
            failed += 1
            lastError = error
        } else if start.isFinite, start > 0, end.isFinite, end >= start {
            gpuSamples += 1
            let duration = began > 0 && began <= start ? (end - began) * 1000 : 0
            if timings.count == Self.history { timings.removeFirst() }
            let window = duration > 0 && deadline > start ? (deadline - start) * 1000 : 0
            timings.append(Timing(sequence: gpuSamples, gpu: (end - start) * 1000, frame: duration,
                                  began: began, gpuStart: start, gpuWindowMs: window))
            #if os(macOS)
            if offscreen { timings[timings.count - 1].offscreen = true }
            #endif
            if end >= gpuEndTime {
                gpuStartTime = start
                gpuEndTime = end
                frameMilliseconds = duration
            }
        }
    }

    mutating func recordPresentation(_ time: Double, target: Double = 0, began: Double = 0) {
        let valid = time.isFinite && time > 0
        if valid {
            presented += 1
            if stamps.count == Self.history { stamps.removeFirst() }
            stamps.append(time)
            if time > presentedTime {
                previousPresentedTime = presentedTime
                presentedTime = time
            } else if time < presentedTime, time > previousPresentedTime {
                previousPresentedTime = time
            }
        } else {
            skipped += 1
            #if os(macOS)
            if time != 0 { invalidPresentations += 1 }
            #endif
        }
        let delay = valid && target.isFinite && target > 0 && time > target ? (time - target) * 1000 : 0
        if outcomes.count == Self.history { outcomes.removeFirst() }
        outcomes.append(Presentation(sequence: presentationSamples, time: valid ? time : 0, delay: delay, began: began))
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

    var recorded: [(time: Double, id: Int)] {
        entries.filter { $0.id > 0 }
    }
}

nonisolated final class MetalFlightMetrics: Sendable {
    private struct State {
        var occupied = 0
        var next = 0
        var snapshot = MetalFlightSnapshot()
        var frames = PresentedFrames()
        #if os(macOS)
        var changed: (@MainActor @Sendable () -> Void)?
        #endif
    }

    private let state = Mutex(State())

    func snapshot() -> MetalFlightSnapshot {
        state.withLock { $0.snapshot }
    }

    #if os(macOS)
    func observe(_ changed: (@MainActor @Sendable () -> Void)?) -> (time: Double, snapshot: MetalFlightSnapshot) {
        state.withLock {
            $0.changed = changed
            return (CACurrentMediaTime(), $0.snapshot)
        }
    }
    #endif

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

    func submit() {
        state.withLock { $0.snapshot.recordSubmission() }
    }

    private func record(_ event: (inout State) -> Void) {
        #if os(macOS)
        let changed = state.withLock { value in
            event(&value)
            return value.changed
        }
        if let changed { Task { @MainActor in changed() } }
        #else
        state.withLock { event(&$0) }
        #endif
    }

    func complete(_ slot: Int, start: Double, end: Double, error: String?, began: Double, deadline: Double,
                  offscreen: Bool) {
        record {
            $0.snapshot.recordCompletion(start: start, end: end, error: error, began: began, deadline: deadline,
                                         offscreen: offscreen)
            $0.occupied &= ~(1 << slot)
        }
    }

    func frame(at time: Double) -> Int {
        state.withLock { $0.frames.frame(at: time) }
    }

    func presentedFrames() -> [(time: Double, id: Int)] {
        state.withLock { $0.frames.recorded }
    }

    func present(_ time: Double, id: Int, target: Double = 0, began: Double = 0) {
        record {
            $0.frames.record(id, at: time)
            $0.snapshot.recordPresentation(time, target: target, began: began)
        }
    }
}

nonisolated final class MetalFlight {
    private static let serials = Atomic<Int>(0)

    fileprivate let began: Double
    fileprivate(set) var committed = 0.0
    let serial: Int
    let slot: Int
    let commandBuffer: any MTL4CommandBuffer
    let residency: any MTLResidencySet
    fileprivate let followsTransfers: Bool
    fileprivate private(set) var transfers = false
    fileprivate var retained: [Any] = []

    var awaitsTransfers: Bool { transfers || followsTransfers }

    fileprivate init(began: Double, slot: Int, commandBuffer: any MTL4CommandBuffer, residency: any MTLResidencySet,
                     followsTransfers: Bool) {
        self.began = began
        serial = Self.serials.wrappingAdd(1, ordering: .relaxed).newValue
        self.slot = slot
        self.commandBuffer = commandBuffer
        self.residency = residency
        self.followsTransfers = followsTransfers
    }

    func keep(_ object: Any) {
        retained.append(object)
    }

    func recordTransfers() {
        transfers = true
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

    static let capacity = 3
    private let queue: any MTL4CommandQueue
    private let handover: DrawableHandover
    private var layerResidency: (any MTLResidencySet)?
    private var slots: [Slot]
    private var transferFlights = 0
    let metrics: MetalFlightMetrics

    convenience init(device: any MTLDevice, metrics: MetalFlightMetrics? = nil) throws {
        guard device.supportsFamily(.metal4), let queue = device.makeMTL4CommandQueue() else {
            throw Failure.unavailable
        }
        try self.init(queue: queue, metrics: metrics)
    }

    init(queue: any MTL4CommandQueue, metrics: MetalFlightMetrics? = nil) throws {
        guard let handover = DrawableHandover(device: queue.device) else { throw Failure.unavailable }
        self.queue = queue
        self.handover = handover
        self.metrics = metrics ?? MetalFlightMetrics()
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
        let recording = slots.contains { $0.recording != nil }
        let slot = slots[index]
        slot.allocator.reset()
        slot.commandBuffer.beginCommandBuffer(allocator: slot.allocator)
        let flight = MetalFlight(began: start, slot: index, commandBuffer: slot.commandBuffer, residency: slot.residency,
                                 followsTransfers: transferFlights > 0 || recording)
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
                target: Double = 0, deadline: Double = 0, completed: (@Sendable (Bool) -> Void)? = nil) throws {
        let index = flight.slot
        guard slots[index].recording === flight else { throw Failure.invalidFlight }
        var picture: DrawableHandover.Picture?
        if let drawable {
            let layer = drawable.layer
            guard drawable.texture.device === queue.device, layer.device === queue.device else {
                abort(flight)
                throw Failure.incompatibleDrawable
            }
            guard let sealed = handover.seal(drawable) else {
                abort(flight)
                throw Failure.unavailable
            }
            picture = sealed
            let layerSet = layer.residencySet
            if layerSet !== layerResidency {
                if let layerResidency { queue.removeResidencySet(layerResidency) }
                queue.addResidencySet(layerSet)
                layerResidency = layerSet
            }
            flight.keep(layerSet)
            flight.keep(drawable)
            drawable.addPresentedHandler { [metrics, began = flight.began] in
                metrics.present($0.presentedTime, id: frameID, target: target, began: began)
            }
        }
        flight.residency.commit()
        flight.commandBuffer.useResidencySet(flight.residency)
        flight.commandBuffer.endCommandBuffer()
        slots[index].recording = nil
        if flight.transfers {
            transferFlights = Self.capacity - 1
        } else if flight.followsTransfers, transferFlights > 0 {
            transferFlights -= 1
        }
        let lifetime = Lifetime(queue: queue, slot: slots[index], retained: flight.retained)
        flight.retained = []
        let options = MTL4CommitOptions()
        options.addFeedbackHandler { [metrics, began = flight.began, offscreen = drawable == nil] feedback in
            withExtendedLifetime(lifetime) {
                lifetime.slot.residency.removeAllAllocations()
                lifetime.slot.residency.commit()
                metrics.complete(index, start: feedback.gpuStartTime, end: feedback.gpuEndTime,
                                 error: feedback.error?.localizedDescription, began: began, deadline: deadline,
                                 offscreen: offscreen)
            }
            completed?(feedback.error == nil)
        }
        metrics.submit()
        if let drawable { queue.waitForDrawable(drawable) }
        let commands = [flight.commandBuffer]
        flight.committed = CACurrentMediaTime()
        queue.commit(commands, options: options)
        if let picture { handover.present(picture, after: queue) }
    }
}
