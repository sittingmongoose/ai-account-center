import Compression
import Foundation
import JavaScriptCore
import Metal
import QuartzCore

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

final class DrawingKernel {
    private var state: UnsafeMutableRawPointer?
    private var directSlot: LandscapeSlot?
    private var directGeneration: Int32 = 0
    private var directOutput = false
    private var nextGeneration: Int32 = 1
    private var readyBuffer: (any MTLBuffer)?
    private var readyWords = 0
    private var readyGeneration: Int32 = 0

    init() {
        state = aac_create()
    }

    deinit {
        if let state { aac_destroy(state) }
    }

    func reset() {
        clearDirect()
        if let state { aac_destroy(state) }
        state = aac_create()
    }

    func beginDirect(slot: LandscapeSlot?, in context: JSContext) {
        clearDirect()
        if directOutput != (slot != nil) {
            directOutput = slot != nil
            context.setObject(NSNumber(value: directOutput), forKeyedSubscript: "__aacDirectOutput" as NSString)
        }
        guard let slot else { return }
        directSlot = slot
        directGeneration = nextGeneration
        nextGeneration = nextGeneration == Int32.max - 1 ? 1 : nextGeneration + 1
    }

    func clearDirect() {
        directSlot = nil
        directGeneration = 0
    }

    func takeDirect(from commands: JSValue) -> (any MTLBuffer, Int)? {
        defer {
            readyBuffer = nil
            readyWords = 0
            readyGeneration = 0
        }
        guard let token = commands.forProperty("__aacDirectPacket"), token.isNumber else { return nil }
        let gen = token.toInt32()
        guard gen > 0, gen == readyGeneration, let buffer = readyBuffer, readyWords > 0 else { return nil }
        return (buffer, readyWords)
    }

    func install(in context: JSContext) {
        let step: @convention(block) (JSValue, JSValue, Int32, JSValue) -> Int32 = { [weak self] stable, frame, frameBytes, output in
            guard let self, let state = self.state, frameBytes >= 64 else { return -5 }
            do {
                if !stable.isNull && !stable.isUndefined {
                    let loadRc: Int32 = try stable.withLandscapeBytes { raw in
                        aac_load_scene(state, raw.baseAddress!.assumingMemoryBound(to: UInt8.self), raw.count)
                    }
                    guard loadRc == 0 else { return loadRc }
                }
                if output.isNull || output.isUndefined {
                    guard let slot = self.directSlot, self.directGeneration > 0 else { return -5 }
                    return try frame.withLandscapeBytes { raw in
                        guard Int(frameBytes) <= raw.count else { return -2 }
                        let src = raw.baseAddress!.assumingMemoryBound(to: UInt8.self)
                        var capacity = 65536
                        for _ in 0..<7 {
                            let (buffer, wordsCap) = try slot.reservePacket(minWords: capacity)
                            var written = 0
                            let rc = aac_frame(
                                state, src, Int(frameBytes),
                                buffer.contents().assumingMemoryBound(to: UInt32.self),
                                wordsCap, &written
                            )
                            if rc == -3 && wordsCap < 4_194_304 {
                                capacity = min(4_194_304, max(wordsCap * 2, capacity * 2))
                                continue
                            }
                            guard rc == 0, written > 0, written <= wordsCap else { return rc != 0 ? rc : -5 }
                            self.readyBuffer = buffer
                            self.readyWords = written
                            self.readyGeneration = self.directGeneration
                            return self.directGeneration
                        }
                        return -3
                    }
                }
                return try frame.withLandscapeBytes { raw in
                    guard Int(frameBytes) <= raw.count else { return -2 }
                    let src = raw.baseAddress!.assumingMemoryBound(to: UInt8.self)
                    return try output.withLandscapeBytes { dst in
                        guard dst.count >= 16, dst.count % 4 == 0,
                              let base = dst.baseAddress,
                              Int(bitPattern: base) % 4 == 0 else { return -5 }
                        var written = 0
                        let dstPtr = UnsafeMutableRawPointer(mutating: base).assumingMemoryBound(to: UInt32.self)
                        let rc = aac_frame(state, src, Int(frameBytes), dstPtr, dst.count / 4, &written)
                        return rc == 0 ? Int32(written) : rc
                    }
                }
            } catch {
                return -101
            }
        }
        let resetBlock: @convention(block) () -> Void = { [weak self] in
            self?.reset()
        }
        context.setObject(step, forKeyedSubscript: "__aacKernelStep" as NSString)
        context.setObject(resetBlock, forKeyedSubscript: "__aacKernelReset" as NSString)
    }
}

final class DrawCost {
    var start = 0.0
    var first = 0.0
    var total = 0.0
    var prior = 0.0
    var stages = [Double](repeating: 0, count: 12)

    func mark(_ edge: Int32) {
        let instant = CACurrentMediaTime()
        switch edge {
        case 0, 2: start = instant; prior = instant
        case 1: first = instant - start
        case 3: total = (first + (instant - start)) * 1e3
        default:
            stages[Int(edge)-4] = (instant - prior) * 1000
            prior = instant
        }
    }
}

final class LandscapeScene {
    let cost = DrawCost()
    private(set) var pages: LandscapePages?
    private let context: JSContext
    private let world: JSValue
    private let kernel: DrawingKernel?
    let data: LandscapeData

    init(device: any MTLDevice, pipelines: LandscapePipelines, resources: URL,
         enablePacketKernel: Bool = ProcessInfo.processInfo.environment["LANDSCAPE_PACKED"] != "0") throws {
        guard let context = JSContext() else { throw LandscapeFailure.unavailable }
        self.context = context
        let data = try LandscapeData(device: device, pipelines: pipelines, resources: resources)
        self.data = data
        if enablePacketKernel && aac_abi_version() == 2 {
            let nativeKernel = DrawingKernel()
            nativeKernel.install(in: context)
            kernel = nativeKernel
        } else {
            kernel = nil
        }
        let clock: @convention(block) (Int32) -> Void = { [cost] edge in cost.mark(edge) }
        context.setObject(clock, forKeyedSubscript: "__aacClock" as NSString)
        MetalTypography.install(in: context)
        GlacierSurface.install(in: context)
        LandscapeShadows.install(in: context)
        LandscapeShadows.installPose(in: context)
        LandscapeShadows.installNormals(in: context)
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
        context.setObject(LandscapeK5.launch.values, forKeyedSubscript: "__aacK5" as NSString)
        context.evaluateScript(source, withSourceURL: bundle)
        if let exception = context.exception { throw LandscapeFailure.script(exception.toString()) }
        guard let instance = context.objectForKeyedSubscript("aacScenes"), instance.isObject else {
            throw LandscapeFailure.unavailable
        }
        world = instance
    }

    deinit {
        #if LANDSCAPE_LAB
        let retiring = CACurrentMediaTime()
        #endif
        world.invokeMethod("dispose", withArguments: [])
        #if LANDSCAPE_LAB
        let drain = (CACurrentMediaTime()-retiring)*1000
        Task { @MainActor in DemoController.instance?.log(["retire": drain, "start": retiring]) }
        #endif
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
    #if LANDSCAPE_LAB
    var eyeTime: Double? {
        guard let value = world.forProperty("eyeTime"), value.isNumber else { return nil }
        let time = value.toDouble()
        return time.isFinite && time >= 0 ? time : nil
    }
    var shownGrowth: Double? {
        guard let value = world.forProperty("shownGrowth"), value.isNumber else { return nil }
        return value.toDouble()
    }
    var shownEye: SIMD3<Double>? {
        guard let place = world.forProperty("shownEye")?.toArray() as? [Double], place.count == 3 else { return nil }
        return SIMD3(place[0], place[1], place[2])
    }
    #endif

    func point(x: Double, y: Double, frameID: Int? = nil, touch: Bool = false) throws -> String {
        let frame: Any = frameID.map { $0 as Any } ?? NSNull()
        return try call("point", [x, y, frame, touch]).toString()
    }

    func takeDirectPacket(from commands: JSValue) -> (any MTLBuffer, Int)? {
        kernel?.takeDirect(from: commands)
    }

    func frame(_ input: LandscapeFrame, jitter: SIMD2<Float>, slot: Int,
               target: LandscapeSlot? = nil, frameID: Int = 0) throws -> JSValue {
        data.slot = slot
        kernel?.beginDirect(slot: target, in: context)
        defer { kernel?.clearDirect() }
        let result = try call("frame", [
            input.width, input.height, input.outputWidth, input.outputHeight, input.quality,
            jitter.x, jitter.y, input.progress, input.time, input.effects, input.delta, input.now, input.tracking, frameID
        ])
        guard result.isObject else { throw LandscapeFailure.invalidFrame }
        return result
    }
}
