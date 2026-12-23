import Foundation
import JavaScriptCore
import Metal
import QuartzCore

struct LandscapeResult: Sendable {
    let changing: Bool
    let refining: Bool
    let committed: Double
    let resolve: LandscapeResolve
    let draws: Int
    let triangles: Int
    #if LANDSCAPE_LAB
    let eyeTime: Double?
    let shownEye: SIMD3<Double>?
    let shownGrowth: Double?
    let frame: Int
    #endif
}

final class LandscapeRenderer {
    #if LANDSCAPE_LAB
    private let costMode = Int(ProcessInfo.processInfo.environment["LANDSCAPE_COST"] ?? "0") ?? 0
    private var diagnostic: Bool { costMode != 0 }
    private var visiblePrograms: [String] = []
    private var historyPrograms = [Int: [String]]()
    private let sampled = ProcessInfo.processInfo.environment["LANDSCAPE_TIMESTAMPS"] == "1"
    private var counter = 0
    private let glowStudy = Int(ProcessInfo.processInfo.environment["LANDSCAPE_GLOW"] ?? "0") ?? 0
    private let batchSize = max(1, Int(ProcessInfo.processInfo.environment["LANDSCAPE_BATCH"] ?? "1") ?? 1)
    private var recorded = [Int: (any MTL4CounterHeap, Double, Float)]()
    private func gate(_ slot: Int, _ device: any MTLDevice, _ began: Double, _ quality: Float) -> (any MTL4CounterHeap)? {
        guard sampled else { return nil }
        let size = diagnostic ? 8 : 5
        if let (heap, previous, ratio) = recorded.removeValue(forKey: slot),
           let bytes = try? heap.resolveCounterRange(0..<size), bytes.count == size * 8 {
            let stamps = bytes.withUnsafeBytes { raw in
                (0..<size).map { raw.loadUnaligned(fromByteOffset: $0 * 8, as: UInt64.self) }
            }
            let ms = 1000 / Double(device.queryTimestampFrequency())
            if stamps.max() != UInt64.max, ms.isFinite {
                let sorted = diagnostic ? [0,1,5,6,7,2,3,4].map { stamps[$0] } : stamps
                guard sorted == sorted.sorted() else { return nil }
                let keys = historyPrograms.removeValue(forKey: slot) ?? []
                let passes = (0..<(size-1)).map { Double(sorted[$0+1] - sorted[$0]) * ms }
                Task { @MainActor in
                    DemoController.instance?.log(["passMs": passes, "passTime": previous, "passRatio": ratio, "programs": keys])
                }
            }
        }
        counter += 1
        guard diagnostic || glowStudy != 0 || counter % 13 == 5 else { return nil }
        let descriptor = MTL4CounterHeapDescriptor()
        descriptor.count = size
        descriptor.type = .timestamp
        guard let heap = try? device.makeCounterHeap(descriptor: descriptor) else { return nil }
        recorded[slot] = (heap, began, quality)
        return heap
    }
    private(set) var directPacket = false
    private(set) var testPhases = SIMD4<Double>.zero
    #endif
    private let flights: MetalFlights
    #if LANDSCAPE_LAB
    var completionProbe: (@Sendable (Bool) -> Void)?
    #endif
    private let frames: [LandscapeSlot]
    #if LANDSCAPE_LAB
    var resolvedDepthBytes: Int { frames.reduce(0) { $0 + $1.resolvedDepthBytes } }
    #endif
    private let scalers: [DisplayScaler]
    private let temporal: TemporalGlass?
    private let finish: MetalFinish
    var finishJoined: Bool { finish.joinedUsed }
    private let mirrorSampler: any MTLSamplerState
    private var history = false
    private var settling = 0
    private(set) var scene: LandscapeScene
    private var previous: LandscapeFrame?
    let builder: LandscapeBuilder
    private var savedPage: LandscapeScene?
    private var delivery: LandscapeDelivery?
    private var loading: Task<Void, Never>?
    private var neighbor = [String]()
    private var planPage = false

    private var departure: (cut: Double, json: String, delivery: LandscapeDelivery, images: [String: LandscapeData.Image])?
    private var replay = false
    private var acceptsPoints = false
    private var frameID = 0
    private var held: (press: Double, id: Int)?
    private(set) var outgoing: MetalFinish.Exposure?
    private var captureSlot: LandscapeSlot?
    private var mixedSlot: Int?

    deinit { loading?.cancel() }

    private var auxiliaryExtent: SIMD2<Int>?
    var auxiliarySurfaces: [LandscapeSurface] { frames.compactMap(\.auxiliary) }
    var metrics: MetalFlightSnapshot { flights.snapshot() }
    #if LANDSCAPE_LAB
    var shown: [(time: Double, id: Int)] { flights.metrics.presentedFrames() }
    #endif
    var capabilities: [String: Bool] {
        var methods = scalers[0].capabilities
        methods["metal4AdaptiveTemporal"] = temporal?.supportsVariableInput == true
        return methods
    }

    let samples: Int

    init(device: any MTLDevice, library: any MTLLibrary, resources: URL, samples: Int = 4,
         queue: (any MTL4CommandQueue)? = nil, metrics: MetalFlightMetrics? = nil) throws {
        #if LANDSCAPE_LAB
        let pipelines = try LandscapePipelines(device: device, library: library, samples: Int(ProcessInfo.processInfo.environment["LANDSCAPE_SAMPLES"] ?? "") ?? samples)
        #else
        let pipelines = try LandscapePipelines(device: device, library: library, samples: samples)
        #endif
        self.samples = pipelines.samples
        if let queue {
            guard queue.device === device else { throw LandscapeFailure.unavailable }
            flights = try MetalFlights(queue: queue, metrics: metrics)
        } else {
            flights = try MetalFlights(device: device, metrics: metrics)
        }
        frames = try (0..<MetalFlights.capacity).map { _ in try LandscapeSlot(device: device, samples: pipelines.samples) }
        scalers = (0..<MetalFlights.capacity).map { _ in DisplayScaler(device: device) }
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

    var entryReady: Bool { departure?.delivery.isReady == true }
    var entryTask: Task<Void, Never>? { departure == nil ? nil : loading }

    var pendingCut: Double? {
        guard let departure, departure.delivery.isPreparing else { return nil }
        return replay ? 0 : departure.cut
    }

    func pin(_ press: Double, at stamp: Double) throws {
        let id = acceptsPoints ? flights.metrics.frame(at: stamp) : 0
        held = (press, id)
        try scene.pin(id)
    }

    func point(x: Double, y: Double, at stamp: Double? = nil, press: Double? = nil) throws -> String {
        guard acceptsPoints else { return "null" }
        let id = press != nil && held?.press == press ? held?.id : stamp.map { flights.metrics.frame(at: $0) }
        return try scene.point(x: x, y: y, frameID: id, touch: true)
    }

    func restart() {
        replay = true
        outgoing = nil
        captureSlot = nil
        mixedSlot = nil
        acceptsPoints = false
    }

    func navigate(_ json: String) throws {
        replay = false
        acceptsPoints = false
        guard let previous else { try set(json); return }
        let cut = try scene.depart(json)
        guard cut > 0, let state = try scene.capture(departing: true) else {
            if let departure {
                self.departure = nil
                clearPage()
                try scene.set(json, inheriting: departure.json)
                planPage = scene.pages != nil
                return
            }
            try set(json)
            return
        }
        clearPage()
        planPage = false
        let images = departure?.images ?? scene.data.namedImages
        let refresh = LandscapeRefresh(json: json, state: state, frame: previous.entered, images: Set(images.keys))
        let offer = LandscapeDelivery()
        departure = (cut, json, offer, images)
        loading = builder.schedule(refresh, into: offer, priority: .userInitiated)
    }

    @discardableResult
    private func finishDeparture() throws -> Bool {
        guard let departure else { return false }
        self.departure = nil
        loading?.cancel()
        loading = nil
        guard let next = departure.delivery.take(), let state = try scene.capture(departing: true),
              next.data.resolve(using: departure.images) else {
            try set(departure.json)
            return false
        }
        try next.restore(state)
        scene = next
        planPage = next.pages != nil
        history = false
        return true
    }

    @discardableResult
    func set(_ json: String) throws -> Bool {
        acceptsPoints = false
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
        loading = builder.schedule(refresh, into: offer, priority: .utility)
    }

    func preparation(_ json: String) throws -> LandscapeRefresh? {
        guard let previous, let state = try scene.capture() else { return nil }
        return LandscapeRefresh(json: json, state: state, frame: previous.entered, images: Set(scene.data.namedImages.keys))
    }

    func activate(_ next: LandscapeScene) throws -> Bool {
        guard let state = try scene.capture(), next.data.resolve(using: scene.data.namedImages) else { return false }
        try next.restore(state)
        clearPage()
        acceptsPoints = false
        replay = false
        departure = nil
        scene = next
        planPage = next.pages != nil
        return true
    }

    func render(_ input: LandscapeFrame, into texture: any MTLTexture, drawable: (any CAMetalDrawable)? = nil,
                began: Double = CACurrentMediaTime(), target: Double = 0, deadline: Double = 0,
                audio: (@MainActor @Sendable (Double, LandscapeSound) -> Void)? = nil,
                timestamps: (any MTL4CounterHeap)? = nil,
                recordedSound: ((LandscapeSound) -> Void)? = nil) throws -> LandscapeResult? {
        guard texture.width == input.outputWidth, texture.height == input.outputHeight,
              flights.snapshot().failed == 0 else { throw LandscapeFailure.invalidFrame }
        let layoutChange = !input.sharesLayout(with: previous)
        let scalerChange = layoutChange || previous?.width != input.width || previous?.height != input.height ||
            previous?.regions != input.regions
        let retire = scalerChange && previous.map { $0.resolve != .native } == true
        guard let flight = try flights.begin(at: began, replacingEffects: retire) else { return nil }
        #if LANDSCAPE_LAB
        let timestamps = timestamps ?? gate(flight.slot, texture.device, began, input.quality)
        #endif
        let frame = frames[flight.slot]
        let command = flight.commandBuffer
        let residency = flight.residency
        do {
            if let departure, input.progress >= departure.cut || (replay && pendingCut == nil) {
                try finishDeparture()
            }
            if replay && departure == nil {
                try scene.restart()
                replay = false
            }
            if layoutChange {
                temporal?.discard()
                history = false
            }
            if scalerChange {
                for scaler in scalers { scaler.discard() }
            }
            if !history || input.reset || input.width != previous?.width || input.height != previous?.height {
                settling = 8
            }
            let jitter = input.resolve == .temporal ? temporal?.prepare(
                width: input.width, regions: input.regions, reset: !history || input.reset, variable: input.adaptiveTemporal
            ) : nil
            frameID += 1
            #if LANDSCAPE_LAB
            let tickA = CACurrentMediaTime()
            #endif
            let commands = try scene.frame(input, jitter: jitter ?? .zero, slot: flight.slot, target: frame, frameID: frameID)
            #if LANDSCAPE_LAB
            let tickB = CACurrentMediaTime()
            let eyeTime = scene.eyeTime
            let shownEye = scene.shownEye
            let shownGrowth = scene.shownGrowth
            #endif
            let amount = input.progress < 0.4 ? commands.forProperty("dissolve") : nil
            let remaining = amount?.isNumber == true ? Float(amount?.toDouble() ?? 0) : 0
            let defocus = remaining != 0 ? Float(commands.forProperty("defocus")?.toDouble() ?? 0) : 0
            if remaining > 0, let mixedSlot, outgoing?.matches(input.regions, height: input.outputHeight) == true,
               commands.forProperty("retainField")?.toBool() == true {
                outgoing = try finish.capture(slot: mixedSlot, regions: input.regions, height: input.outputHeight)
                captureSlot = nil
            }
            if remaining > 0, let outgoing, outgoing.matches(input.regions, height: input.outputHeight) {
                captureSlot?.preserve(outgoing.image)
                captureSlot = nil
                flight.keep(outgoing)
            } else {
                outgoing = nil
                captureSlot = nil
            }
            let (packet, count): (any MTLBuffer, Int)
            if let direct = scene.takeDirectPacket(from: commands) {
                #if LANDSCAPE_LAB
                directPacket = true
                #endif
                (packet, count) = direct
            } else {
                #if LANDSCAPE_LAB
                directPacket = false
                #endif
                (packet, count) = try commands.withLandscapeBytes { (try frame.upload($0), $0.count / 4) }
            }
            if let timestamps {
                flight.keep(timestamps)
                command.writeTimestamp(counterHeap: timestamps, index: 0)
            }
            try scene.data.prepare(flight)
            var encoder = try LandscapeEncoder(flight: flight, slot: frame, packet: packet, count: count,
                                               data: scene.data, mirrorSampler: mirrorSampler)
            let contactValue = commands.forProperty("contact")
            let strength = commands.forProperty("brightness")
            let brightness: Float? = strength?.isNumber == true ? Float(strength?.toDouble() ?? 0) : nil
            let tone = commands.forProperty("cinematic")
            guard tone?.isNumber == true else { throw LandscapeFailure.command }
            let cinematic = Float(tone?.toDouble() ?? 0)
            let contact: UInt32? = contactValue?.isNumber == true ? UInt32(clamping: contactValue?.toInt32() ?? 0) : nil
            var paneShades: [MetalFinish.PaneShade]?
            if let data = commands.forProperty("paneShadow"), data.isObject {
                paneShades = try data.withLandscapeBytes { try MetalFinish.paneShades($0.bindMemory(to: Float.self)) }
            }
            let preserveDepth = jitter != nil || paneShades != nil ||
                MetalFinish.needsDepth(effects: input.effects, quality: input.quality, contact: contact)
            #if LANDSCAPE_LAB
            encoder.costProbe = diagnostic
            if costMode == 3 {
                encoder.comparing = true
                encoder.outer = counter.isMultiple(of: 2)
                historyPrograms[flight.slot] = [encoder.outer ? "ABBA" : "BAAB"]
            }
            if costMode == 2, !visiblePrograms.isEmpty {
                let keys = (0..<3).map { visiblePrograms[(counter*3+$0+(counter*3)/visiblePrograms.count) % visiblePrograms.count] }
                encoder.hidden = keys
                historyPrograms[flight.slot] = keys
            }
            #endif
            let surface = try encoder.encode(input, preserveDepth: preserveDepth, timestamps: timestamps)
            guard (paneShades == nil) == (encoder.paneShadowMap == nil) else { throw LandscapeFailure.command }
            var paneShadow: MetalFinish.PaneShadow?
            if let map = encoder.paneShadowMap, let paneShades { paneShadow = MetalFinish.PaneShadow(map: map, panes: paneShades) }
            #if LANDSCAPE_LAB
            if costMode == 2 { visiblePrograms = encoder.collected.sorted() }
            let tickC = CACurrentMediaTime()
            #endif
            let extent = frame.auxiliary.map { SIMD2($0.width, $0.height) }
            if auxiliaryExtent != extent {
                for slot in frames where slot !== frame { slot.discardAuxiliary() }
                auxiliaryExtent = extent
            }
            if let timestamps { command.writeTimestamp(counterHeap: timestamps, index: 2) }
            var sky: TemporalGlass.Sky?
            if jitter != nil, let data = commands.forProperty("skyMotion"), data.isObject {
                sky = try data.withLandscapeBytes { TemporalGlass.Sky($0.bindMemory(to: Float.self)) }
            }
            let images = try jitter == nil ? nil : temporal?.scale(
                commandBuffer: command, residency: residency, slot: flight.slot, source: surface.color,
                depth: surface.depth(preserving: preserveDepth), regions: input.regions, projections: encoder.projections, sky: sky, retain: flight.keep
            )
            history = images != nil
            if jitter != nil && !history {
                flights.retireEffects()
                temporal?.discard()
            }
            settling = history ? max(0, settling - 1) : 0
            let spatial = scalers[flight.slot]
            let enhanced = images ?? (input.resolve != .native && input.width < input.outputWidth
                ? spatial.scale(commandBuffer: command, source: surface.color, regions: input.regions, residency: residency, retain: flight.keep)
                : nil)
            if let timestamps { command.writeTimestamp(counterHeap: timestamps, index: 3) }
            let reconstruction: LandscapeResolve = history ? .temporal : enhanced != nil ? .spatial : .native
            if drawable == nil { residency.addAllocation(texture) }
            #if LANDSCAPE_LAB
            let sample = max(0, counter - 1) / batchSize
            let alternate = !(sample & 7).nonzeroBitCount.isMultiple(of: 2)
            finish.experiment = glowStudy < 0 ? -glowStudy : alternate ? glowStudy : 0
            #endif
            finish.backdrop = input.backdrop
            try finish.encode(commandBuffer: command, residency: residency, slot: flight.slot,
                              source: surface.color, depth: surface.depth(preserving: preserveDepth), regions: input.regions,
                              enhanced: enhanced, destination: texture, limit: input.limit,
                              cinematic: cinematic, effects: input.effects, quality: input.quality, brightness: brightness, contact: contact,
                              jitter: history ? jitter ?? .zero : .zero, bend: encoder.bend, joined: input.joined, volume: encoder.volume,
                              outgoing: outgoing, remaining: remaining, defocus: defocus.isFinite ? defocus : 0,
                              dependencies: encoder.dependencies, paneShadow: paneShadow)
            mixedSlot = remaining > 0 && outgoing != nil ? flight.slot : nil
            if remaining < 0 {
                outgoing = MetalFinish.Exposure(image: surface.color, regions: input.regions, outputHeight: input.outputHeight)
                captureSlot = frame
                flight.keep(surface)
            }
            if let timestamps { command.writeTimestamp(counterHeap: timestamps, index: 4) }
            #if LANDSCAPE_LAB
            if glowStudy != 0 {
                historyPrograms[flight.slot] = [String(counter), String(finish.experiment), String(finish.trialUsed)]
            }
            #endif
            flight.keep(frame)
            flight.keep(scene.data)
            flight.keep(mirrorSampler)
            flight.keep(finish)
            flight.keep(spatial)
            if let temporal, history { flight.keep(temporal) }
            if let audio, let drawable {
                let sound = LandscapeSound(commands)
                drawable.addPresentedHandler { surface in
                    let timestamp = surface.presentedTime
                    guard timestamp > 0 else { return }
                    Task { @MainActor in audio(timestamp, sound) }
                }
            }
            #if LANDSCAPE_LAB
            let tickD = CACurrentMediaTime()
            try flights.submit(flight, drawable: drawable, frameID: frameID, target: target, deadline: deadline, completed:completionProbe)
            testPhases = SIMD4((tickB-tickA)*1000, scene.cost.total, (tickC-tickB)*1000, (tickD-tickC)*1000)
            #else
            try flights.submit(flight, drawable: drawable, frameID: frameID, target: target, deadline: deadline)
            #endif
            recordedSound?(LandscapeSound(commands))
            scene.data.submitted()
            acceptsPoints = departure == nil
            previous = input
            if planPage { preparePage() }
            #if LANDSCAPE_LAB
            return LandscapeResult(changing: packet.contents().load(fromByteOffset: 8, as: UInt32.self) != 0,
                                   refining: settling > 0, committed: flight.committed,
                                   resolve: reconstruction, draws: encoder.draws, triangles: encoder.triangles, eyeTime: eyeTime,
                                   shownEye: shownEye, shownGrowth: shownGrowth, frame: frameID)
            #else
            return LandscapeResult(changing: packet.contents().load(fromByteOffset: 8, as: UInt32.self) != 0,
                                   refining: settling > 0, committed: flight.committed,
                                   resolve: reconstruction, draws: encoder.draws, triangles: encoder.triangles)
            #endif
        } catch {
            history = false
            flights.abort(flight)
            throw error
        }
    }
}
