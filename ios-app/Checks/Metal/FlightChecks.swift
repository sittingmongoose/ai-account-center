import Metal

@main
struct FlightChecks {
    final class Release {
        let group: DispatchGroup

        init(_ group: DispatchGroup) {
            self.group = group
            group.enter()
        }

        deinit {
            group.leave()
        }
    }

    static func main() throws {
        guard let device = MTLCreateSystemDefaultDevice() else { fatalError("Metal 4 GPU required") }
        try rotation(device)
        try effects(device)
        try transfers(device)
        accounting()
        let load = try pressure(device)
        let teardown = try earlyTeardown(device)
        print("\(device.name) Metal 4: rotation, abort, stale handles, transfer windows and feedback accounting passed")
        print("Pressure: \(load.completed) completed, peak \(load.peakInFlight), \(load.busy) busy, \(load.gpuSamples) GPU timestamps")
        print("Teardown: \(teardown.completed) completed, \(teardown.failed) errors, \(teardown.presented) presented, ordered bindings passed")
    }

    static func rotation(_ device: any MTLDevice) throws {
        let flights = try MetalFlights(device: device)
        let other = try MetalFlights(device: device)
        let first = try flights.begin()!
        let second = try flights.begin()!
        let third = try flights.begin()!
        precondition([first.slot, second.slot, third.slot] == [0, 1, 2])
        let released = DispatchGroup()
        second.keep(Release(released))
        second.residency.addAllocation(device.makeBuffer(length: 256)!)
        other.abort(second)
        try reject(second, by: other)
        let fourth = try flights.begin()
        precondition(fourth == nil)
        flights.abort(second)
        precondition(released.wait(timeout: .now()) == .success)
        let replacement = try flights.begin()!
        precondition(replacement.slot == second.slot && replacement.commandBuffer === second.commandBuffer)
        precondition(replacement.residency.allocationCount == 0)
        flights.abort(second)
        try reject(second, by: flights)
        let full = try flights.begin()
        precondition(full == nil)
        for flight in [first, replacement, third] { flights.abort(flight) }
        precondition(flights.snapshot().busy == 2 && flights.snapshot().submitted == 0)
    }

    static func effects(_ device: any MTLDevice) throws {
        let flights = try MetalFlights(device: device)
        let base = try (0..<3).map { _ in try flights.begin()! }
        flights.abort(base[1])
        let next = try flights.begin(replacingEffects: true)!
        precondition(next.slot == 1 && next.commandBuffer !== base[1].commandBuffer)
        flights.abort(base[0])
        flights.abort(base[2])
        let second = try flights.begin()!
        let third = try flights.begin()!
        let refreshed = [next, second, third].sorted { $0.slot < $1.slot }
        for flight in refreshed {
            precondition(flight.commandBuffer !== base[flight.slot].commandBuffer)
            flights.abort(flight)
        }
        for _ in 0..<3 {
            let flight = try flights.begin()!
            precondition(flight.commandBuffer === refreshed[flight.slot].commandBuffer)
            flights.abort(flight)
        }
    }

    static func transfers(_ device: any MTLDevice) throws {
        let flights = try MetalFlights(device: device)
        let done = DispatchSemaphore(value: 0)
        func finish(_ flight: MetalFlight) throws {
            try flights.submit(flight) { _ in done.signal() }
            precondition(done.wait(timeout: .now() + 10) == .success)
        }
        func cycle(_ records: Bool = false) throws -> Bool {
            let flight = try flights.begin()!
            if records { flight.recordTransfers() }
            let awaits = flight.awaitsTransfers
            try finish(flight)
            return awaits
        }
        let idle = try cycle()
        let source = try cycle(true)
        let following = try (0..<MetalFlights.capacity).map { _ in try cycle() }
        precondition(!idle && source && following == [true, true, false])
        let renewed = try [cycle(true), cycle(), cycle(true), cycle(), cycle(), cycle()]
        precondition(renewed == [true, true, true, true, true, false])
        let first = try flights.begin()!
        let concurrent = try flights.begin()!
        precondition(!first.awaitsTransfers && concurrent.awaitsTransfers)
        first.recordTransfers()
        precondition(first.awaitsTransfers)
        try finish(first)
        try finish(concurrent)
        let afterConcurrent = try (0..<MetalFlights.capacity).map { _ in try cycle() }
        precondition(afterConcurrent == [true, false, false])
        let dropped = try flights.begin()!
        dropped.recordTransfers()
        flights.abort(dropped)
        let afterDropped = try cycle()
        let opened = try cycle(true)
        let abandoned = try flights.begin()!
        precondition(abandoned.awaitsTransfers)
        flights.abort(abandoned)
        let afterAbandoned = try (0..<MetalFlights.capacity).map { _ in try cycle() }
        precondition(!afterDropped && opened && afterAbandoned == [true, true, false])
    }

    static func reject(_ flight: MetalFlight, by flights: MetalFlights) throws {
        do {
            try flights.submit(flight)
            fatalError("Invalid flight accepted")
        } catch MetalFlights.Failure.invalidFlight {}
    }

    static func accounting() {
        var frames = PresentedFrames()
        frames.record(1, at: 1.0)
        frames.record(3, at: 1.02)
        frames.record(2, at: 1.01)
        frames.record(4, at: 0)
        frames.record(5, at: .nan)
        precondition(frames.frame(at: 0.999) == 0)
        precondition(frames.frame(at: 1.009) == 1)
        precondition(frames.frame(at: 1.01) == 2)
        precondition(frames.frame(at: 1.019) == 2)
        precondition(frames.frame(at: 1.02) == 3)
        precondition(frames.frame(at: 998) == 3)
        for id in 6...21 { frames.record(id, at: Double(id)) }
        precondition(frames.frame(at: 1.02) == 0 && frames.frame(at: 6) == 6)
        var sample = MetalFlightSnapshot()
        sample.recordSubmission()
        sample.recordCompletion(start: 1, end: 2, error: "failed")
        for _ in 0..<3 { sample.recordSubmission() }
        sample.recordCompletion(start: .nan, end: 3, error: nil)
        sample.recordCompletion(start: 5, end: 5.125, error: nil, began: 4.875)
        sample.recordCompletion(start: 3, end: 4, error: nil)
        precondition(sample.completed == 4 && sample.inFlight == 0 && sample.failed == 1 && sample.lastError == "failed")
        precondition(sample.gpuSamples == 2 && sample.gpuMilliseconds == 125 && sample.presented == 0)
        precondition(sample.frameMilliseconds == 250)
        for time in [0, 4, 7, 5, 3, .nan] { sample.recordPresentation(time) }
        precondition(sample.presented == 4 && sample.skipped == 2)
        precondition(sample.presentedTime == 7 && sample.previousPresentedTime == 5)
        precondition(sample.presentationSamples == 6 && sample.deliveries(after: 0).count == 6)
        var deliveries = MetalFlightSnapshot()
        deliveries.recordPresentation(10.017, target: 10.0, began: 9.98)
        deliveries.recordPresentation(0, target: 10.033, began: 10.0)
        let recent = Array(deliveries.deliveries(after: 0))
        precondition(recent.count == 2 && !recent[0].skipped && abs(recent[0].delay - 17) < 0.001 && recent[0].began == 9.98)
        precondition(recent[1].skipped && recent[1].delay == 0 && recent[1].began == 10.0 && recent[1].sequence == 2)
    }

    static func encode(_ flight: MetalFlight, buffer: any MTLBuffer, value: UInt8, released: DispatchGroup) {
        precondition(flight.residency.allocationCount == 0)
        flight.keep(Release(released))
        flight.residency.addAllocation(buffer)
        let encoder = flight.commandBuffer.makeComputeCommandEncoder()!
        encoder.fill(buffer: buffer, range: 0..<buffer.length, value: value)
        encoder.endEncoding()
    }

    static func verify(_ buffer: any MTLBuffer, value: UInt8) {
        let bytes = buffer.contents()
        for offset in [0, buffer.length / 2, buffer.length - 1] {
            precondition(bytes.load(fromByteOffset: offset, as: UInt8.self) == value)
        }
    }

    static func pressure(_ device: any MTLDevice) throws -> MetalFlightSnapshot {
        let flights = try MetalFlights(device: device)
        let buffers = (0..<3).map { _ in device.makeBuffer(length: 8 << 20, options: .storageModeShared)! }
        let released = DispatchGroup()
        let reader = DispatchGroup()
        let metrics = flights.metrics
        reader.enter()
        DispatchQueue.global().async {
            defer { reader.leave() }
            for _ in 0..<10_000 {
                let sample = metrics.snapshot()
                precondition((0...3).contains(sample.inFlight) && sample.completed <= sample.submitted)
                precondition(sample.gpuSamples <= sample.completed && sample.failed == 0)
            }
        }
        for batch in 0..<32 {
            try autoreleasepool {
                let pending = try (0..<3).map { _ in try flights.begin()! }
                let overflow = try flights.begin()
                precondition(overflow == nil)
                for flight in pending {
                    let value = UInt8(batch * 3 + flight.slot + 1)
                    encode(flight, buffer: buffers[flight.slot], value: value, released: released)
                    try flights.submit(flight)
                    try reject(flight, by: flights)
                    flights.abort(flight)
                }
            }
            precondition(released.wait(timeout: .now() + 5) == .success)
            for slot in buffers.indices { verify(buffers[slot], value: UInt8(batch * 3 + slot + 1)) }
        }
        precondition(reader.wait(timeout: .now() + 5) == .success)
        let result = flights.snapshot()
        precondition(result.submitted == 96 && result.completed == 96 && result.busy == 32)
        precondition(result.failed == 0 && result.gpuSamples > 0 && result.gpuMilliseconds > 0)
        precondition(result.frameMilliseconds >= result.gpuMilliseconds)
        precondition(result.presented == 0 && result.skipped == 0 && result.presentedTime == 0)
        return result
    }

    static func appendDigits(_ flight: MetalFlight, pipeline: any MTLComputePipelineState,
                             output: any MTLBuffer, first: UInt32) throws {
        let device = output.device
        let inputs = device.makeBuffer(length: 512, options: .storageModeShared)!
        let descriptor = MTL4ArgumentTableDescriptor()
        descriptor.maxBufferBindCount = 2
        let table = try device.makeArgumentTable(descriptor: descriptor)
        flight.keep(table)
        flight.residency.addAllocation(pipeline)
        flight.residency.addAllocation(inputs)
        flight.residency.addAllocation(output)
        let encoder = flight.commandBuffer.makeComputeCommandEncoder()!
        encoder.barrier(afterQueueStages: .dispatch, beforeStages: .dispatch, visibilityOptions: .device)
        encoder.setComputePipelineState(pipeline)
        encoder.setArgumentTable(table)
        let one = MTLSize(width: 1, height: 1, depth: 1)
        for index in 0..<2 {
            let offset = index * 256
            inputs.contents().storeBytes(of: first + UInt32(index), toByteOffset: offset, as: UInt32.self)
            table.setAddress(inputs.gpuAddress + UInt64(offset), index: 0)
            table.setAddress(output.gpuAddress + UInt64(offset), index: 1)
            encoder.dispatchThreads(threadsPerGrid: one, threadsPerThreadgroup: one)
        }
        encoder.endEncoding()
    }

    static func earlyTeardown(_ device: any MTLDevice) throws -> MetalFlightSnapshot {
        let releases = (0..<3).map { _ in DispatchGroup() }
        let buffer = device.makeBuffer(length: 512, options: .storageModeShared)!
        buffer.contents().initializeMemory(as: UInt8.self, repeating: 0, count: buffer.length)
        weak var owner: MetalFlights?
        let gate = device.makeSharedEvent()!
        defer { gate.signaledValue = 1 }
        let metrics = try autoreleasepool {
            let library = try device.makeLibrary(source: """
                kernel void appendDigit(constant uint &digit [[buffer(0)]], device uint &result [[buffer(1)]]) {
                    result = result * 10 + digit;
                }
                """, options: nil)
            let compiler = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
            let function = MTL4LibraryFunctionDescriptor()
            function.name = "appendDigit"
            function.library = library
            let descriptor = MTL4ComputePipelineDescriptor()
            descriptor.computeFunctionDescriptor = function
            let pipeline = try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
            let queue = device.makeMTL4CommandQueue()!
            let flights = try MetalFlights(queue: queue)
            queue.waitForEvent(gate, value: 1)
            owner = flights
            for first: UInt32 in [1, 3, 5] {
                let flight = try flights.begin()!
                flight.keep(Release(releases[flight.slot]))
                try appendDigits(flight, pipeline: pipeline, output: buffer, first: first)
                try flights.submit(flight)
                flights.abort(flight)
            }
            for _ in 0..<64 {
                let full = try flights.begin()
                precondition(full == nil)
            }
            return flights.metrics
        }
        precondition(owner == nil && metrics.snapshot().inFlight == 3 && metrics.snapshot().busy == 64)
        for release in releases { precondition(release.wait(timeout: .now()) == .timedOut) }
        gate.signaledValue = 1
        for release in releases { precondition(release.wait(timeout: .now() + 5) == .success) }
        let result = metrics.snapshot()
        precondition(result.completed == 3 && result.failed == 0 && result.peakInFlight == 3)
        precondition(buffer.contents().load(as: UInt32.self) == 135)
        precondition(buffer.contents().load(fromByteOffset: 256, as: UInt32.self) == 246)
        return result
    }
}
