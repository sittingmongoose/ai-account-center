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
        let slots: [Int]
        let bytes: Int
    }

    let pipeline: LandscapePipeline
    let primitive: MTLPrimitiveType
    let uniforms: Int
    let index: Int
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
        attributes = zip(description.buffers, style.attributes).map { ($0, $1.location + 1) }
        textures = description.slots
    }
}

final class LandscapeData {
    private final class Stream {
        var active: any MTLBuffer
        var slots: [Int: any MTLBuffer] = [:]
        var current = Set<Int>()

        init(buffer: any MTLBuffer) {
            active = buffer
        }
    }

    struct Image {
        let texture: any MTLTexture
        let sampler: any MTLSamplerState
        let asset: String?
    }

    private let device: any MTLDevice
    private let pipelines: LandscapePipelines
    private let maps: MetalMaps
    private let decoder = JSONDecoder()
    private var buffers = [Int: Stream]()
    private var images = [Int: Image]()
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
        for (id, key) in deferred { images[id] = assets[key] }
        deferred.removeAll()
        return true
    }

    func buffer(_ id: Int) throws -> any MTLBuffer {
        guard let stream = buffers[id] else { throw LandscapeFailure.vertexData }
        guard !stream.slots.isEmpty else { return stream.active }
        if stream.current.contains(slot), let version = stream.slots[slot] { return version }
        let count = stream.active.length
        let target: any MTLBuffer
        if let same = stream.slots[slot], same.length == count {
            target = same
        } else {
            guard let copy = device.makeBuffer(length: count, options: .storageModeShared) else {
                throw LandscapeFailure.vertexData
            }
            stream.slots[slot] = copy
            target = copy
        }
        target.contents().copyMemory(from: stream.active.contents(), byteCount: count)
        stream.current.insert(slot)
        return target
    }

    func draw(_ id: Int) throws -> LandscapeDraw {
        guard let draw = draws[id] else { throw LandscapeFailure.vertexLayout }
        return draw
    }

    func image(_ id: Int) throws -> Image {
        guard let result = images[id] else { throw LandscapeFailure.missingImage }
        return result
    }

    private func bind(_ kind: Int32, _ id: Int, _ metadata: String, _ bytes: JSValue) throws {
        switch kind {
        case 0:
            buffers.removeValue(forKey: id)
            images.removeValue(forKey: id)
            deferred.removeValue(forKey: id)
            draws.removeValue(forKey: id)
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
                buffer.contents().copyMemory(from: raw.baseAddress!, byteCount: raw.count)
                if let stream {
                    stream.slots[slot] = buffer
                    stream.active = buffer
                    stream.current = [slot]
                } else {
                    buffers[id] = Stream(buffer: buffer)
                }
            }
        case 2:
            let data = try bytes.isUndefined || bytes.isNull ? nil : bytes.withLandscapeBytes { Data($0) }
            if data == nil, inherited.contains(metadata) {
                deferred[id] = metadata
                return
            }
            let (texture, sampler) = try maps.make(metadata, bytes: data)
            if data == nil { unsubmittedMaps = true }
            images[id] = Image(texture: texture, sampler: sampler, asset: data == nil ? metadata : nil)
        case 3:
            let description = try decoder.decode(LandscapeDraw.Description.self, from: Data(metadata.utf8))
            draws[id] = try LandscapeDraw(description, pipelines: pipelines)
        default:
            throw LandscapeFailure.vertexLayout
        }
    }
}
