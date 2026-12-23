import Foundation
import JavaScriptCore
import Metal

enum LandscapeFailure: Error {
    case script(String)
    case vertexData, missingImage, command, vertexLayout, unavailable, invalidFrame
}

extension JSValue {
    func withLandscapeBytes<T>(_ body: (UnsafeRawBufferPointer) throws -> T) throws -> T {
        guard let context = context?.jsGlobalContextRef, let value = jsValueRef, isObject,
              let object = JSValueToObject(context, value, nil) else { throw LandscapeFailure.vertexData }
        let length = JSObjectGetTypedArrayByteLength(context, object, nil)
        let offset = JSObjectGetTypedArrayByteOffset(context, object, nil)
        guard length > 0, length <= 64 << 20, offset >= 0,
              let address = JSObjectGetTypedArrayBytesPtr(context, object, nil) else {
            throw LandscapeFailure.vertexData
        }
        return try withExtendedLifetime(self) {
            try body(UnsafeRawBufferPointer(start: address.advanced(by: offset), count: length))
        }
    }
}

final class LandscapeDraw {
    struct Description: Decodable {
        let style: LandscapeStyle
        let role: LandscapeRole?
        let buffers: [Int]
        let index: Int
        let indexBytes: Int
        let slots: [Int]
        let bytes: Int
    }

    #if LANDSCAPE_LAB
    let shaderName: String
    #endif
    let pipeline: LandscapePipeline
    let costume: LandscapeCostume?
    private(set) var worn: LandscapePipeline?
    let primitive: MTLPrimitiveType
    let uniforms: Int
    let index: Int
    let indexBytes: Int
    let indexType: MTLIndexType
    let attributes: [(buffer: Int, slot: Int)]
    let textures: [Int]
    fileprivate var inputs: LandscapeDrawInputs?

    init(_ description: Description, pipelines: LandscapePipelines) throws {
        let style = description.style
        #if LANDSCAPE_LAB
        shaderName = style.key
        #endif
        guard style.attributes.count == description.buffers.count,
              style.attributes.allSatisfy({ (0..<(LandscapeSlot.bufferBindings - 1)).contains($0.location) }),
              description.slots.allSatisfy({ (0..<LandscapeSlot.textureBindings).contains($0) }),
              description.bytes >= 0, description.bytes % 16 == 0 else { throw LandscapeFailure.vertexLayout }
        pipeline = try pipelines.pipeline(style)
        costume = description.role.map { LandscapeCostume(style: style, role: $0) }
        primitive = switch style.primitive {
        case "point": .point
        case "line": .line
        case "strip": .lineStrip
        default: .triangle
        }
        uniforms = description.bytes / 4
        index = description.index
        indexBytes = description.indexBytes
        guard index >= 0, index == 0 ? indexBytes == 0 : indexBytes == 2 || indexBytes == 4 else {
            throw LandscapeFailure.vertexLayout
        }
        indexType = indexBytes == 2 ? .uint16 : .uint32
        attributes = zip(description.buffers, style.attributes).map { ($0, $1.location + 1) }
        textures = description.slots
    }

    func dress(_ pipelines: LandscapePipelines) throws {
        guard worn == nil, let costume else { return }
        worn = try pipelines.pipeline(costume)
    }
}

struct LandscapeDrawInputs {
    let attributes: [(stream: LandscapeStream, slot: Int)]
    let index: LandscapeStream?
}

enum LandscapeChange: Equatable {
    case unchanged
    case bytes(Range<Int>)
    case whole

    init(declared metadata: String, count: Int, previous: Int) {
        let extent = Int(metadata) ?? 0
        if previous != count || extent == 0 || extent <= -count || extent >= count {
            self = .whole
        } else {
            self = .bytes(extent > 0 ? 0..<extent : (count + extent)..<count)
        }
    }

    func merged(with other: LandscapeChange) -> LandscapeChange {
        switch (self, other) {
        case (.whole, _), (_, .whole): .whole
        case (.unchanged, _): other
        case (_, .unchanged): self
        case let (.bytes(mine), .bytes(theirs)):
            .bytes(min(mine.lowerBound, theirs.lowerBound)..<max(mine.upperBound, theirs.upperBound))
        }
    }

    func range(in length: Int) -> Range<Int> {
        switch self {
        case .unchanged: 0..<0
        case .bytes(let range): range
        case .whole: 0..<length
        }
    }
}

struct LandscapeBufferVersion {
    let buffer: any MTLBuffer
    let address: UInt64
    let length: Int
    let contents: UnsafeMutableRawPointer

    init(device: any MTLDevice, length: Int) throws {
        guard let buffer = device.makeBuffer(length: length, options: .storageModeShared) else {
            throw LandscapeFailure.vertexData
        }
        self.buffer = buffer
        address = buffer.gpuAddress
        self.length = buffer.length
        contents = buffer.contents()
    }

    func copy(_ change: LandscapeChange, from source: UnsafeRawPointer) {
        let range = change.range(in: length)
        contents.advanced(by: range.lowerBound).copyMemory(from: source.advanced(by: range.lowerBound),
                                                           byteCount: range.count)
    }
}

final class LandscapeStream {
    private let device: any MTLDevice
    private(set) var latest: LandscapeBufferVersion
    private(set) var sharedByFlights = true
    private var versions: [LandscapeBufferVersion?]
    private var pending: [LandscapeChange]
    private var residentFlight: Int?

    init(device: any MTLDevice, bytes: UnsafeRawBufferPointer) throws {
        guard !bytes.isEmpty, let source = bytes.baseAddress else { throw LandscapeFailure.vertexData }
        self.device = device
        let first = try LandscapeBufferVersion(device: device, length: bytes.count)
        first.copy(.whole, from: source)
        latest = first
        versions = Array(repeating: nil, count: MetalFlights.capacity)
        pending = Array(repeating: .whole, count: MetalFlights.capacity)
    }

    func write(_ bytes: UnsafeRawBufferPointer, declared metadata: String, slot: Int) throws {
        guard versions.indices.contains(slot) else { throw LandscapeFailure.invalidFrame }
        guard !bytes.isEmpty, let source = bytes.baseAddress else { throw LandscapeFailure.vertexData }
        let change = LandscapeChange(declared: metadata, count: bytes.count, previous: latest.length)
        let target: LandscapeBufferVersion
        let transfer: LandscapeChange
        if let reusable = versions[slot], reusable.length == bytes.count {
            target = reusable
            transfer = pending[slot].merged(with: change)
        } else {
            target = try LandscapeBufferVersion(device: device, length: bytes.count)
            transfer = .whole
        }
        target.copy(transfer, from: source)
        for other in pending.indices where other != slot {
            pending[other] = pending[other].merged(with: change)
        }
        pending[slot] = .unchanged
        versions[slot] = target
        latest = target
        sharedByFlights = false
        residentFlight = nil
    }

    func version(in flight: MetalFlight) throws -> LandscapeBufferVersion {
        if sharedByFlights { return latest }
        if residentFlight == flight.serial, let ready = versions[flight.slot] { return ready }
        let ready = try synchronized(flight.slot)
        flight.residency.addAllocation(ready.buffer)
        residentFlight = flight.serial
        return ready
    }

    private func synchronized(_ slot: Int) throws -> LandscapeBufferVersion {
        guard versions.indices.contains(slot) else { throw LandscapeFailure.invalidFrame }
        if pending[slot] == .unchanged, let ready = versions[slot] { return ready }
        let target: LandscapeBufferVersion
        let transfer: LandscapeChange
        if let reusable = versions[slot], reusable.length == latest.length {
            target = reusable
            transfer = pending[slot]
        } else {
            target = try LandscapeBufferVersion(device: device, length: latest.length)
            transfer = .whole
        }
        target.copy(transfer, from: latest.contents)
        versions[slot] = target
        pending[slot] = .unchanged
        return target
    }
}

struct LandscapeTextureBinding {
    let texture: MTLResourceID
    let sampler: MTLResourceID
    let textureIdentity: ObjectIdentifier
    let samplerIdentity: ObjectIdentifier

    init(texture: any MTLTexture, sampler: any MTLSamplerState) {
        self.texture = texture.gpuResourceID
        self.sampler = sampler.gpuResourceID
        textureIdentity = ObjectIdentifier(texture)
        samplerIdentity = ObjectIdentifier(sampler)
    }
}

final class LandscapeData {
    final class Image {
        let texture: any MTLTexture
        let sampler: any MTLSamplerState
        let asset: String?
        let perFrame: Bool
        let rowFormat: String?
        let rowBytes: Int
        let width: Int
        let binding: LandscapeTextureBinding
        fileprivate var residentFlight: Int?

        init(_ texture: any MTLTexture, _ sampler: any MTLSamplerState, _ metadata: String, _ size: Int?) {
            self.texture = texture
            self.sampler = sampler
            binding = LandscapeTextureBinding(texture: texture, sampler: sampler)
            width = texture.width
            asset = size == nil ? metadata : nil
            perFrame = size != nil && texture.height == 1
            rowFormat = perFrame && MetalMaps.rowWritable(texture) ? metadata : nil
            rowBytes = size ?? 0
        }
    }

    private struct Resources {
        let allocations: any MTLResidencySet
        let samplers: [any MTLSamplerState]
    }

    private var resources: Resources?

    private struct DenseTable<Value> {
        private static var limit: Int { 4096 }
        private var fast = [Value?]()
        private var overflow = [Int: Value]()
        private(set) var count = 0

        subscript(_ id: Int) -> Value? {
            get {
                if id >= 0 && id < fast.count { return fast[id] }
                return overflow[id]
            }
            set {
                if id >= 0 && id < Self.limit {
                    if let value = newValue {
                        if id >= fast.count {
                            fast.append(contentsOf: repeatElement(nil as Value?, count: id + 1 - fast.count))
                        }
                        if fast[id] == nil { count += 1 }
                        fast[id] = value
                    } else if id < fast.count, fast[id] != nil {
                        fast[id] = nil
                        count -= 1
                    }
                } else {
                    let existed = overflow[id] != nil
                    overflow[id] = newValue
                    if existed && newValue == nil { count -= 1 }
                    else if !existed && newValue != nil { count += 1 }
                }
            }
        }

        func forEachValue(_ body: (Value) throws -> Void) rethrows {
            for item in fast {
                if let item { try body(item) }
            }
            for item in overflow.values { try body(item) }
        }
    }

    private let device: any MTLDevice
    private let pipelines: LandscapePipelines
    private let maps: MetalMaps
    private let decoder = JSONDecoder()
    private var streams = DenseTable<LandscapeStream>()
    private var images = DenseTable<Image>()
    private var rows = [Image]()
    private var inherited = Set<String>()
    private var deferred = [Int: String]()
    private var unsubmittedMaps = false
    private var draws = DenseTable<LandscapeDraw>()
    private var error: (any Error)?
    private var dressed = false
    private var unprepared: Set<LandscapeCostume> = []
    var slot = 0

    init(device: any MTLDevice, pipelines: LandscapePipelines, resources: URL) throws {
        self.device = device
        self.pipelines = pipelines
        maps = try MetalMaps(device: device, resources: resources.appendingPathComponent("AACMaps"))
    }

    func install(in context: JSContext) {
        let bind: @convention(block) (Int32, Int32, String, JSValue) -> Void = { [weak self] kind, id, metadata, data in
            guard let self, self.error == nil else { return }
            do {
                try self.bind(kind, Int(id), metadata, data)
            } catch {
                self.error = error
            }
        }
        context.setObject(bind, forKeyedSubscript: "__aacBind" as NSString)
    }

    func check() throws {
        if let error { throw error }
    }

    var needsPreparation: Bool { maps.needsPreparation }

    func prepare(_ flight: MetalFlight) throws {
        try maps.generate(commandBuffer: flight.commandBuffer, residency: flight.residency, retain: flight.keep)
    }

    func submitted() {
        unsubmittedMaps = false
    }

    var namedImages: [String: Image] {
        guard !unsubmittedMaps else { return [:] }
        var result = [String: Image]()
        images.forEachValue { image in
            if let key = image.asset { result[key] = image }
        }
        return result
    }

    func reusing<Result>(_ assets: Set<String>, during prepare: () throws -> Result) rethrows -> Result {
        inherited = assets
        defer { inherited = [] }
        return try prepare()
    }

    func resolve(using assets: [String: Image]) -> Bool {
        guard deferred.values.allSatisfy({ assets[$0] != nil }) else { return false }
        for (id, key) in deferred { setImage(assets[key], id: id) }
        deferred.removeAll()
        return true
    }

    func attach(to flight: MetalFlight) throws {
        let snapshot = try stableResources()
        flight.commandBuffer.useResidencySet(snapshot.allocations)
        flight.keep(snapshot)
    }

    func stableAllocations() throws -> any MTLResidencySet {
        try stableResources().allocations
    }

    private func stableResources() throws -> Resources {
        if let resources { return resources }
        let stable = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
        streams.forEachValue { stream in
            if stream.sharedByFlights { stable.addAllocation(stream.latest.buffer) }
        }
        var samplers = [any MTLSamplerState]()
        samplers.reserveCapacity(images.count)
        images.forEachValue { image in
            if !image.perFrame {
                stable.addAllocation(image.texture)
                samplers.append(image.sampler)
            }
        }
        draws.forEachValue { draw in
            for pipeline in [draw.pipeline, draw.worn] {
                if let pipeline { stable.addAllocation(pipeline.state) }
                if let multisample = pipeline?.multisample { stable.addAllocation(multisample) }
            }
        }
        stable.commit()
        let snapshot = Resources(allocations: stable, samplers: samplers)
        resources = snapshot
        return snapshot
    }

    func takeUnprepared() -> Set<LandscapeCostume> {
        defer { unprepared = [] }
        return unprepared
    }

    func dress() throws {
        guard !dressed else { return }
        try draws.forEachValue { try $0.dress(pipelines) }
        dressed = true
        resources = nil
    }

    func buffer(_ id: Int, flight: MetalFlight) throws -> LandscapeBufferVersion {
        guard let stream = streams[id] else { throw LandscapeFailure.vertexData }
        return try stream.version(in: flight)
    }

    func inputs(of draw: LandscapeDraw) throws -> LandscapeDrawInputs {
        if let resolved = draw.inputs { return resolved }
        let attributes: [(stream: LandscapeStream, slot: Int)] = try draw.attributes.map { attribute in
            guard let stream = streams[attribute.buffer] else { throw LandscapeFailure.vertexData }
            return (stream: stream, slot: attribute.slot)
        }
        let resolved = LandscapeDrawInputs(attributes: attributes, index: draw.index > 0 ? streams[draw.index] : nil)
        draw.inputs = resolved
        return resolved
    }

    func draw(_ id: Int) throws -> LandscapeDraw {
        guard let draw = draws[id] else { throw LandscapeFailure.vertexLayout }
        return draw
    }

    func image(_ id: Int, flight: MetalFlight) throws -> Image {
        guard let result = images[id] else { throw LandscapeFailure.missingImage }
        if result.perFrame, result.residentFlight != flight.serial {
            flight.residency.addAllocation(result.texture)
            flight.keep(result)
            result.residentFlight = flight.serial
        }
        return result
    }

    private func setStream(_ stream: LandscapeStream?, id: Int) {
        let previous = streams[id]
        guard previous != nil || stream != nil else { return }
        streams[id] = stream
        draws.forEachValue { $0.inputs = nil }
        if previous?.sharedByFlights == true || stream?.sharedByFlights == true { resources = nil }
    }

    private func setImage(_ image: Image?, id: Int) {
        let previous = images[id]
        images[id] = image
        if previous?.perFrame == false || image?.perFrame == false { resources = nil }
    }

    private func setDraw(_ draw: LandscapeDraw?, id: Int) {
        let previous = draws[id]
        draws[id] = draw
        if previous != nil || draw != nil { resources = nil }
    }

    private func bind(_ kind: Int32, _ id: Int, _ metadata: String, _ bytes: JSValue) throws {
        switch kind {
        case 0:
            setStream(nil, id: id)
            setImage(nil, id: id)
            deferred.removeValue(forKey: id)
            setDraw(nil, id: id)
        case 1:
            try bytes.withLandscapeBytes { raw in
                if let stream = streams[id] {
                    let stable = stream.sharedByFlights
                    try stream.write(raw, declared: metadata, slot: slot)
                    if stable { resources = nil }
                } else {
                    let stream = try LandscapeStream(device: device, bytes: raw)
                    setStream(stream, id: id)
                }
            }
        case 2:
            let provided = !bytes.isUndefined && !bytes.isNull
            if provided {
                for index in rows.indices where rows[index].rowFormat == metadata {
                    guard isKnownUniquelyReferenced(&rows[index]) else { continue }
                    let row = rows[index]
                    try bytes.withLandscapeBytes { raw in
                        guard raw.count == row.rowBytes, let source = raw.baseAddress else { throw LandscapeFailure.vertexData }
                        row.texture.replace(region: MTLRegionMake2D(0, 0, row.width, 1), mipmapLevel: 0,
                                            withBytes: source, bytesPerRow: raw.count)
                    }
                    setImage(row, id: id)
                    return
                }
            }
            let image: Image
            if provided {
                image = try bytes.withLandscapeBytes { raw in
                    let (texture, sampler) = try maps.make(metadata, source: raw)
                    return Image(texture, sampler, metadata, raw.count)
                }
            } else if inherited.contains(metadata) {
                deferred[id] = metadata
                return
            } else {
                let (texture, sampler) = try maps.make(metadata, bytes: nil)
                unsubmittedMaps = true
                image = Image(texture, sampler, metadata, nil)
            }
            if image.rowFormat != nil && rows.count < 6 { rows.append(image) }
            setImage(image, id: id)
        case 3:
            let description = try decoder.decode(LandscapeDraw.Description.self, from: Data(metadata.utf8))
            let draw = try LandscapeDraw(description, pipelines: pipelines)
            if dressed {
                try draw.dress(pipelines)
            } else if let costume = draw.costume {
                unprepared.insert(costume)
            }
            setDraw(draw, id: id)
        default:
            throw LandscapeFailure.vertexLayout
        }
    }
}
