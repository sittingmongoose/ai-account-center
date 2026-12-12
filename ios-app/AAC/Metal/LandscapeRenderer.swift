import Foundation
import Metal
import QuartzCore

struct LandscapeResult: Sendable {
    let changing: Bool
    let resolve: LandscapeResolve
    let draws: Int
    let triangles: Int
}

final class LandscapeRenderer {
    private let flights: MetalFlights
    private let frames: [LandscapeSlot]
    private let scalers: [DisplayScaler]
    private let temporal: TemporalGlass?
    private let finish: MetalFinish
    private let mirrorSampler: any MTLSamplerState
    private var history = false
    private var settling = 0
    private var method: LandscapeResolve?
    private var layout = [SIMD4<Int32>]()
    private var previousWidth = 0
    private(set) var scene: LandscapeScene
    private var previous: LandscapeFrame?
    let builder: LandscapeBuilder
    private var savedPage: LandscapeScene?
    private var delivery: LandscapeDelivery?
    private var loading: Task<Void, Never>?
    private var neighbor = [String]()
    private var planPage = false

    deinit { loading?.cancel() }

    var metrics: MetalFlightSnapshot { flights.snapshot() }
    var capabilities: [String: Bool] { scalers[0].capabilities }

    let samples: Int

    init(device: any MTLDevice, library: any MTLLibrary, resources: URL, samples: Int = 4,
         queue: (any MTL4CommandQueue)? = nil) throws {
        let pipelines = try LandscapePipelines(device: device, library: library, samples: samples)
        self.samples = pipelines.samples
        if let queue {
            guard queue.device === device else { throw LandscapeFailure.unavailable }
            flights = try MetalFlights(queue: queue)
        } else {
            flights = try MetalFlights(device: device)
        }
        frames = try (0..<3).map { _ in try LandscapeSlot(device: device, samples: pipelines.samples) }
        scalers = (0..<3).map { _ in DisplayScaler(device: device) }
        temporal = try? TemporalGlass(device: device, library: library)
        finish = try MetalFinish(device: device, library: library)
        let descriptor = MTLSamplerDescriptor()
        descriptor.supportArgumentBuffers = true
        descriptor.minFilter = .linear
        descriptor.magFilter = .linear
        guard let sampler = device.makeSamplerState(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        mirrorSampler = sampler
        let styles = try Data(contentsOf: resources.appendingPathComponent("AACStyles.json"))
        try pipelines.warmUp(JSONDecoder().decode([LandscapeStyle].self, from: styles))
        scene = try LandscapeScene(device: device, pipelines: pipelines, resources: resources)
        builder = LandscapeBuilder(device: device, library: library, resources: resources,
                                   samples: self.samples, pipelines: pipelines.prepared)
    }

    var pageReady: Bool { savedPage != nil || delivery?.isReady == true }

    private func clearPage() {
        loading?.cancel()
        loading = nil
        savedPage = nil
        if let delivery, delivery.isReady {
            Task(priority: .utility) { _ = delivery.take() }
        }
        delivery = nil
        neighbor = []
    }

    @discardableResult
    func set(_ json: String) throws -> Bool {
        defer { planPage = scene.pages != nil }
        if let pages = scene.pages {
            let requested = try scene.crossing(json)
            if !requested.isEmpty {
                if pages.here.contains(where: { $0.utf8.elementsEqual(requested.utf8) }) {
                    try scene.set(json)
                    return false
                }
                if neighbor.contains(where: { $0.utf8.elementsEqual(requested.utf8) }),
                   let state = try scene.capture(page: true), let next = savedPage ?? delivery?.take(),
                   next.data.resolve(using: scene.data.namedImages) {
                    try next.restore(state)
                    try next.set(json)
                    clearPage()
                    savedPage = scene
                    neighbor = pages.here
                    scene = next
                    return true
                }
            }
        }
        clearPage()
        try scene.set(json)
        return false
    }

    private func preparePage() {
        guard planPage, let pages = scene.pages else { return }
        if pages.there == neighbor {
            planPage = false
            return
        }
        guard let previous, let state = try? scene.capture(page: true) else { return }
        planPage = false
        clearPage()
        guard let json = try? scene.neighboringPage(pages.target) else { return }
        let refresh = LandscapeRefresh(json: json, state: state, frame: previous, images: Set(scene.data.namedImages.keys))
        let offer = LandscapeDelivery()
        delivery = offer
        neighbor = pages.there
        loading = Task(priority: .utility) { [builder] in
            guard let next = try? await builder.make(refresh), !Task.isCancelled else { return }
            offer.put(next)
        }
    }

    func preparation(_ json: String) throws -> LandscapeRefresh? {
        guard let previous, let state = try scene.capture() else { return nil }
        return LandscapeRefresh(json: json, state: state, frame: previous, images: Set(scene.data.namedImages.keys))
    }

    func activate(_ next: LandscapeScene) throws -> Bool {
        guard let state = try scene.capture(), next.data.resolve(using: scene.data.namedImages) else { return false }
        try next.restore(state)
        clearPage()
        scene = next
        planPage = next.pages != nil
        return true
    }

    func render(_ input: LandscapeFrame, into texture: any MTLTexture, drawable: (any CAMetalDrawable)? = nil,
                presentedAt: Double = 0, began: Double = CACurrentMediaTime()) throws -> LandscapeResult? {
        guard texture.width == input.outputWidth, texture.height == input.outputHeight,
              flights.snapshot().failed == 0 else { throw LandscapeFailure.invalidFrame }
        guard let flight = try flights.begin(at: began) else { return nil }
        let frame = frames[flight.slot]
        let command = flight.commandBuffer
        let residency = flight.residency
        do {
            let layoutChanged = method != input.resolve || input.regions != layout || previousWidth != input.width
            if layoutChanged {
                temporal?.discard()
                for scaler in scalers { scaler.discard() }
                history = false
                layout = input.regions
                previousWidth = input.width
                method = input.resolve
            }
            if !history || input.reset { settling = 8 }
            let jitter = input.resolve == .temporal ? temporal?.prepare(
                width: input.width, regions: input.regions, reset: !history || input.reset
            ) : nil
            let commands = try scene.frame(input, jitter: jitter ?? .zero, slot: flight.slot)
            let (packet, count) = try commands.withLandscapeBytes { (try frame.upload($0), $0.count / 4) }
            try scene.data.prepare(flight.commandBuffer, flight.residency)
            var encoder = try LandscapeEncoder(flight: flight, slot: frame, packet: packet, count: count,
                                               data: scene.data, mirrorSampler: mirrorSampler)
            let surface = try encoder.encode(input)
            let images = try jitter == nil ? nil : temporal?.scale(
                commandBuffer: command, residency: residency, slot: flight.slot, source: surface.color,
                depth: surface.depth, regions: input.regions, projections: encoder.projections, retain: flight.keep
            )
            history = images != nil
            if jitter != nil && !history { temporal?.discard() }
            settling = history ? max(0, settling - 1) : 0
            let spatial = scalers[flight.slot]
            let enhanced = images ?? (input.resolve != .native && input.width < input.outputWidth
                ? spatial.scale(commandBuffer: command, source: surface.color, regions: input.regions, residency: residency, retain: flight.keep)
                : nil)
            let reconstruction: LandscapeResolve = history ? .temporal : enhanced != nil ? .spatial : .native
            if drawable == nil { residency.addAllocation(texture) }
            try finish.encode(commandBuffer: command, residency: residency, slot: flight.slot,
                              source: surface.color, depth: surface.depth, regions: input.regions,
                              enhanced: enhanced, destination: texture, limit: input.limit,
                              cinematic: input.cinematic, effects: input.effects, quality: input.quality,
                              jitter: history ? jitter ?? .zero : .zero)
            flight.keep(frame)
            flight.keep(scene.data)
            flight.keep(mirrorSampler)
            flight.keep(finish)
            flight.keep(spatial)
            if let temporal, history { flight.keep(temporal) }
            try flights.submit(flight, drawable: drawable, presentedAt: presentedAt)
            scene.data.submitted()
            previous = input
            if planPage { preparePage() }
            return LandscapeResult(changing: settling > 0 || packet.contents().load(fromByteOffset: 8, as: UInt32.self) != 0,
                                   resolve: reconstruction, draws: encoder.draws, triangles: encoder.triangles)
        } catch {
            history = false
            flights.abort(flight)
            throw error
        }
    }
}
