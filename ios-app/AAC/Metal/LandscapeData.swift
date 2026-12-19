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

struct LandscapeDraw {
    struct Description: Decodable {
        let style: LandscapeStyle
        let buffers: [Int]
        let index: Int
        let indexBytes: Int
        let slots: [Int]
        let bytes: Int
    }

    let pipeline: LandscapePipeline
    let primitive: MTLPrimitiveType
    let uniforms: Int
    let index: Int
    let indexBytes: Int
    let attributes: [(buffer: Int, slot: Int)]
    let textures: [Int]

    init(_ description: Description, pipelines: LandscapePipelines) throws {
        let style = description.style
        guard style.attributes.count == description.buffers.count,
              description.slots.allSatisfy({ (0..<16).contains($0) }),
              description.bytes >= 0, description.bytes % 16 == 0 else { throw LandscapeFailure.vertexLayout }
        pipeline = try pipelines.pipeline(style)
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
        attributes = zip(description.buffers, style.attributes).map { ($0, $1.location + 1) }
        textures = description.slots
    }
}

final class LandscapeData {
    private final class Stream {
        var active: any MTLBuffer
        var slots: [Int: any MTLBuffer] = [:]
        var current = Set<Int>()

        private var changed: Range<Int>?

        init(buffer: any MTLBuffer) {
            active = buffer
        }

        func include(_ metadata: String, count: Int) {
            let extent = Int(metadata) ?? 0
            if active.length != count || extent == 0 || extent <= -count || extent >= count {
                changed = 0..<count
            } else {
                let written = extent > 0 ? 0..<extent : (count + extent)..<count
                if let prior = changed {
                    changed = min(prior.lowerBound, written.lowerBound)..<max(prior.upperBound, written.upperBound)
                } else {
                    changed = written
                }
            }
        }

        func upload(_ address: UnsafeRawPointer, to buffer: any MTLBuffer, slot: Int) {
            let range = slots[slot] === buffer ? (changed ?? 0..<buffer.length) : 0..<buffer.length
            buffer.contents().advanced(by: range.lowerBound).copyMemory(
                from: address.advanced(by: range.lowerBound), byteCount: range.count
            )
            slots[slot] = buffer
        }
    }

    final class Image {
        let texture: any MTLTexture
        let sampler: any MTLSamplerState
        let asset: String?
        let perFrame: Bool
        let rowFormat: String?
        let rowBytes: Int

        init(_ texture: any MTLTexture, _ sampler: any MTLSamplerState, _ metadata: String, _ size: Int?) {
            self.texture = texture
            self.sampler = sampler
            asset = size == nil ? metadata : nil
            perFrame = size != nil && texture.height == 1
            rowFormat = perFrame && texture.depth == 1 && texture.mipmapLevelCount == 1 ? metadata : nil
            rowBytes = size ?? 0
        }
    }

    private struct Resources {
        let allocations: any MTLResidencySet
        let samplers: [any MTLSamplerState]
    }

    private var resources: Resources?

    private let device: any MTLDevice
    private let pipelines: LandscapePipelines
    private let maps: MetalMaps
    private let decoder = JSONDecoder()
    private var buffers = [Int: Stream]()
    private var images = [Int: Image]()
    private var rows = [Image]()
    private var inherited = Set<String>()
    private var deferred = [Int: String]()
    private var unsubmittedMaps = false
    private var draws = [Int: LandscapeDraw]()
    private var error: (any Error)?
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

    var needsMipmaps: Bool { maps.needsMipmaps }

    func prepare(_ command: any MTL4CommandBuffer, _ residency: any MTLResidencySet) throws {
        try maps.generate(commandBuffer: command, residency: residency)
    }

    func submitted() {
        unsubmittedMaps = false
    }

    var namedImages: [String: Image] {
        guard !unsubmittedMaps else { return [:] }
        return images.values.reduce(into: [:]) { result, image in
            if let key = image.asset { result[key] = image }
        }
    }

    func reusing(_ assets: Set<String>, during prepare: () throws -> Void) rethrows {
        inherited = assets
        defer { inherited = [] }
        try prepare()
    }

    func resolve(using assets: [String: Image]) -> Bool {
        guard deferred.values.allSatisfy({ assets[$0] != nil }) else { return false }
        if !deferred.isEmpty { resources = nil }
        for (id, key) in deferred { images[id] = assets[key] }
        deferred.removeAll()
        return true
    }

    func attach(to flight: MetalFlight) throws {
        let snapshot: Resources
        if let resources {
            snapshot = resources
        } else {
            let stable = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
            for stream in buffers.values where stream.slots.isEmpty {
                stable.addAllocation(stream.active)
            }
            var samplers = [any MTLSamplerState]()
            samplers.reserveCapacity(images.count)
            for image in images.values where !image.perFrame {
                stable.addAllocation(image.texture)
                samplers.append(image.sampler)
            }
            for draw in draws.values {
                stable.addAllocation(draw.pipeline.state)
                if let multisample = draw.pipeline.multisample { stable.addAllocation(multisample) }
            }
            stable.commit()
            snapshot = Resources(allocations: stable, samplers: samplers)
            resources = snapshot
        }
        flight.commandBuffer.useResidencySet(snapshot.allocations)
        flight.keep(snapshot)
    }

    func buffer(_ id: Int, flight: MetalFlight) throws -> any MTLBuffer {
        guard let stream = buffers[id] else { throw LandscapeFailure.vertexData }
        guard !stream.slots.isEmpty else { return stream.active }
        if stream.current.contains(slot), let version = stream.slots[slot] {
            flight.residency.addAllocation(version)
            return version
        }
        let count = stream.active.length
        let target: any MTLBuffer
        if let same = stream.slots[slot], same.length == count {
            target = same
        } else {
            guard let copy = device.makeBuffer(length: count, options: .storageModeShared) else {
                throw LandscapeFailure.vertexData
            }
            target = copy
        }
        stream.upload(stream.active.contents(), to: target, slot: slot)
        stream.current.insert(slot)
        flight.residency.addAllocation(target)
        return target
    }

    func draw(_ id: Int) throws -> LandscapeDraw {
        guard let draw = draws[id] else { throw LandscapeFailure.vertexLayout }
        return draw
    }

    func image(_ id: Int, flight: MetalFlight) throws -> Image {
        guard let result = images[id] else { throw LandscapeFailure.missingImage }
        if result.perFrame {
            flight.residency.addAllocation(result.texture)
            flight.keep(result)
        }
        return result
    }

    private func bind(_ kind: Int32, _ id: Int, _ metadata: String, _ bytes: JSValue) throws {
        switch kind {
        case 0:
            if buffers.removeValue(forKey: id)?.slots.isEmpty == true { resources = nil }
            if images.removeValue(forKey: id)?.perFrame == false { resources = nil }
            deferred.removeValue(forKey: id)
            if draws.removeValue(forKey: id) != nil { resources = nil }
        case 1:
            try bytes.withLandscapeBytes { raw in
                let stream = buffers[id]
                let buffer: any MTLBuffer
                if let reuse = stream?.slots[slot], reuse.length == raw.count {
                    buffer = reuse
                } else {
                    guard let vertex = device.makeBuffer(length: raw.count, options: .storageModeShared) else {
                        throw LandscapeFailure.vertexData
                    }
                    buffer = vertex
                }
                if let stream {
                    if stream.slots.isEmpty { resources = nil }
                    stream.include(metadata, count: raw.count)
                    stream.upload(raw.baseAddress!, to: buffer, slot: slot)
                    stream.active = buffer
                    stream.current = [slot]
                } else {
                    resources = nil
                    buffer.contents().copyMemory(from: raw.baseAddress!, byteCount: raw.count)
                    buffers[id] = Stream(buffer: buffer)
                }
            }
        case 2:
            let provided = !bytes.isUndefined && !bytes.isNull
            if provided {
                for index in rows.indices where rows[index].rowFormat == metadata {
                    guard isKnownUniquelyReferenced(&rows[index]) else { continue }
                    let row = rows[index]
                    try bytes.withLandscapeBytes { raw in
                        guard raw.count == row.rowBytes else { throw LandscapeFailure.vertexData }
                        row.texture.replace(region: MTLRegionMake2D(0, 0, row.texture.width, 1), mipmapLevel: 0,
                                            withBytes: raw.baseAddress!, bytesPerRow: raw.count)
                    }
                    if images[id]?.perFrame == false { resources = nil }
                    images[id] = row
                    return
                }
            }
            let data = try provided ? bytes.withLandscapeBytes { Data($0) } : nil
            if data == nil, inherited.contains(metadata) {
                deferred[id] = metadata
                return
            }
            let (texture, sampler) = try maps.make(metadata, bytes: data)
            if data == nil { unsubmittedMaps = true }
            let image = Image(texture, sampler, metadata, data?.count)
            if image.rowFormat != nil && rows.count < 6 { rows.append(image) }
            if !image.perFrame || images[id]?.perFrame == false { resources = nil }
            images[id] = image
        case 3:
            let description = try decoder.decode(LandscapeDraw.Description.self, from: Data(metadata.utf8))
            draws[id] = try LandscapeDraw(description, pipelines: pipelines)
            resources = nil
        default:
            throw LandscapeFailure.vertexLayout
        }
    }
}
