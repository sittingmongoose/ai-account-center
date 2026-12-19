import Compression
import Foundation
import JavaScriptCore
import Metal

struct LandscapeSound: Sendable {
    let kind: String?
    let time: Double?
    let pan: [Double]?
    let levels: [Double]?

    init(_ packet: JSValue) {
        func channels(_ name: String, count: Int = 2) -> [Double]? {
            guard let input = packet.forProperty(name), input.isArray,
                  input.forProperty("length")?.toInt32() == Int32(count) else { return nil }
            var values = [Double]()
            for index in 0..<count {
                guard let item = input.forProperty(String(index)), item.isNumber else { return nil }
                let value = item.toDouble()
                guard (-1...1).contains(value) else { return nil }
                values.append(value)
            }
            return values
        }
        let place = packet.forProperty("soundKind")
        let seconds = packet.forProperty("soundTime")
        kind = place?.isString == true ? place?.toString() : nil
        time = seconds?.isNumber == true && seconds?.toDouble().isFinite == true ? seconds?.toDouble() : nil
        let sources = switch kind {
        case "beams", "columns": 4
        case "heat", "stack", "ribbon": 3
        default: 2
        }
        pan = channels("soundPan", count: sources)
        levels = channels("soundLevels")
    }
}

struct LandscapePages: Decodable {
    let here: [String]
    let there: [String]
    let selected: String
    let target: String
}

final class LandscapeScene {
    private(set) var pages: LandscapePages?
    private let context: JSContext
    private let world: JSValue
    let data: LandscapeData

    init(device: any MTLDevice, pipelines: LandscapePipelines, resources: URL) throws {
        guard let context = JSContext() else { throw LandscapeFailure.unavailable }
        self.context = context
        let data = try LandscapeData(device: device, pipelines: pipelines, resources: resources)
        self.data = data
        MetalTypography.install(in: context)
        GlacierSurface.install(in: context)
        LandscapeShadows.install(in: context)
        LandscapeShadows.installNormals(in: context, compute: GlacierSurface.normals)
        data.install(in: context)
        let decode: @convention(block) (JSValue) -> JSValue? = { value in
            guard value.isString, let source = value.toString(), let parsed = Data(base64Encoded: source),
                  let js = value.context?.jsGlobalContextRef,
                  let object = JSObjectMakeTypedArray(js, kJSTypedArrayTypeUint8Array, parsed.count, nil),
                  let result = JSValue(jsValueRef: object, in: value.context),
                  let pointer = JSObjectGetTypedArrayBytesPtr(js, object, nil) else { return nil }
            parsed.copyBytes(to: pointer.assumingMemoryBound(to: UInt8.self), count: parsed.count)
            return result
        }
        context.setObject(decode, forKeyedSubscript: "__aacBase64" as NSString)
        let scenery = try Data(contentsOf: resources.appendingPathComponent("AACScenery.bin"), options: .mappedIfSafe)
        let read: @convention(block) (JSValue, Int, Int) -> JSValue? = { start, length, packed in
            guard start.isNumber, let context = start.context, let js = context.jsGlobalContextRef else { return nil }
            let offset = Int(start.toInt32())
            let stored = packed > 0 ? packed : length
            guard offset >= 0, length > 0, length <= 16 * 1024 * 1024, packed >= 0, packed < length,
                  stored <= scenery.count, offset <= scenery.count - stored,
                  let object = JSObjectMakeTypedArray(js, kJSTypedArrayTypeUint8Array, length, nil),
                  let result = JSValue(jsValueRef: object, in: context),
                  let pointer = JSObjectGetTypedArrayBytesPtr(js, object, nil) else { return nil }
            let buffer = UnsafeMutableBufferPointer(start: pointer.assumingMemoryBound(to: UInt8.self), count: length)
            if packed == 0 {
                guard scenery.copyBytes(to: buffer, from: offset..<(offset + length)) == length else { return nil }
            } else {
                let count = scenery.withUnsafeBytes { source in
                    compression_decode_buffer(pointer.assumingMemoryBound(to: UInt8.self), length,
                                              source.baseAddress!.advanced(by: offset).assumingMemoryBound(to: UInt8.self),
                                              packed, nil, COMPRESSION_ZLIB)
                }
                guard count == length else { return nil }
            }
            return result
        }
        context.setObject(read, forKeyedSubscript: "__aacScenery" as NSString)
        let bundle = resources.appendingPathComponent("AACScenes.jsbundle")
        let source = try String(contentsOf: bundle, encoding: .utf8)
        context.evaluateScript(source, withSourceURL: bundle)
        if let exception = context.exception { throw LandscapeFailure.script(exception.toString()) }
        guard let instance = context.objectForKeyedSubscript("aacScenes"), instance.isObject else {
            throw LandscapeFailure.unavailable
        }
        world = instance
    }

    deinit {
        world.invokeMethod("dispose", withArguments: [])
    }

    @discardableResult
    private func call(_ name: String, _ arguments: [Any]) throws -> JSValue {
        let result = world.invokeMethod(name, withArguments: arguments)
        if let exception = context.exception { throw LandscapeFailure.script(exception.toString()) }
        try data.check()
        guard let result else { throw LandscapeFailure.unavailable }
        return result
    }

    func set(_ json: String, inheriting pending: String = "") throws {
        let info = try call("set", [json, pending]).toString() ?? ""
        pages = info.isEmpty ? nil : try JSONDecoder().decode(LandscapePages.self, from: Data(info.utf8))
    }

    func neighboringPage(_ target: String) throws -> String {
        try call("neighboringPage", [target]).toString()
    }

    func crossing(_ json: String) throws -> String {
        try call("crossing", [json]).toString()
    }

    func depart(_ json: String) throws -> Double {
        try call("depart", [json]).toDouble()
    }

    func capture(page: Bool = false, departing: Bool = false) throws -> String? {
        guard let state = try call("capture", [page, departing]).toString(), !state.isEmpty else { return nil }
        return state
    }

    func restore(_ json: String) throws { try call("restore", [json]) }
    func configure(_ json: String) throws { try call("configure", [json]) }
    func control(_ json: String) throws { try call("control", [json]) }
    func restart() throws { try call("restart", []) }
    func recenter() throws { try call("recenter", []) }
    func pose(time: Double, offset: SIMD3<Double>, valid: Bool, now: Double) throws {
        try call("pose", [time, offset.x, offset.y, offset.z, valid, now])
    }
    func pin(_ id: Int) throws { try call("pin", [id]) }

    func point(x: Double, y: Double, frameID: Int? = nil) throws -> String {
        if let frameID { return try call("point", [x, y, frameID]).toString() }
        return try call("point", [x, y]).toString()
    }

    func frame(_ input: LandscapeFrame, jitter: SIMD2<Float>, slot: Int, frameID: Int = 0) throws -> JSValue {
        data.slot = slot
        let result = try call("frame", [
            input.width, input.height, input.outputWidth, input.outputHeight, input.quality,
            jitter.x, jitter.y, input.progress, input.time, input.effects, input.delta, input.now, input.tracking, frameID
        ])
        guard result.isObject else { throw LandscapeFailure.invalidFrame }
        return result
    }
}
