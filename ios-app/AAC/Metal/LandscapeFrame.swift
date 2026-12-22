import Metal

enum LandscapeResolve: String, CaseIterable, Sendable {
    case native, spatial, temporal
}

struct LandscapeFrame {
    let width: Int
    let height: Int
    let outputWidth: Int
    let outputHeight: Int
    let regions: [SIMD4<Int32>]
    let joined: Bool
    let quality: Float
    var antialias = true
    var progress = 1.0
    var time = 0.0
    var effects = true
    var cinematic = true
    var delta = 0.0
    var now = 0.0
    var tracking = false
    var reset = false
    var limit: Float = 1
    var backdrop = SIMD3<Float>.zero
    var resolve: LandscapeResolve = .native
    var adaptiveTemporal = false

    var entered: Self {
        var frame = self
        frame.progress = 1
        return frame
    }

    func sharesLayout(with prior: LandscapeFrame?) -> Bool {
        guard let prior, resolve == prior.resolve, adaptiveTemporal == prior.adaptiveTemporal,
              outputWidth == prior.outputWidth, outputHeight == prior.outputHeight,
              regions.count == prior.regions.count else { return false }
        if resolve == .temporal && adaptiveTemporal {
            return regions.indices.allSatisfy { regions[$0].w == prior.regions[$0].w }
        }
        return width == prior.width && regions == prior.regions
    }

    init(width: Int, height: Int, ratio: Double, hinge: Double? = nil, gap: Double = 0) throws {
        guard (1...8192).contains(width), (1...8192).contains(height),
              (0.4...1).contains(ratio) else { throw LandscapeFailure.invalidFrame }
        outputWidth = width
        outputHeight = height
        self.width = max(1, Int((Double(width) * ratio).rounded()))
        self.height = max(1, Int((Double(height) * ratio).rounded()))
        self.quality = Float(ratio)
        if let hinge {
            let top = hinge - gap / 2
            let base = hinge + gap / 2
            guard gap >= 0, top > 0, base < 1 else { throw LandscapeFailure.invalidFrame }
            let upper = Int32((Double(self.height) * top).rounded())
            let lower = Int32((Double(self.height) * base).rounded())
            let topRows = Int32((Double(height) * top).rounded())
            let floorRows = Int32(height) - Int32((Double(height) * base).rounded())
            guard upper > 0, lower < self.height, topRows > 0, floorRows > 0 else {
                throw LandscapeFailure.invalidFrame
            }
            regions = [
                SIMD4(0, upper, Int32(width), topRows),
                SIMD4(lower, Int32(self.height) - lower, Int32(width), floorRows)
            ]
            joined = lower == upper && Int(topRows + floorRows) == height
        } else {
            regions = [SIMD4(0, Int32(self.height), Int32(width), Int32(height))]
            joined = false
        }
    }
}

protocol LandscapeTarget: AnyObject {
    var multisample: (color: any MTLTexture, depth: any MTLTexture, readableDepth: any MTLTexture)? { get }
    func pass(antialias: Bool, preserveDepth: Bool) throws -> MTL4RenderPassDescriptor
}

final class LandscapeSurface: LandscapeTarget {
    let color: any MTLTexture
    let transientDepth: any MTLTexture
    private(set) var storedDepth: (any MTLTexture)?
    let readableDepth: any MTLTexture
    let width: Int
    let height: Int
    private let device: any MTLDevice
    private let mirror: Bool

    var resolvedDepthBytes: Int { storedDepth?.allocatedSize ?? 0 }
    let requestedSamples: Int
    let multisample: (color: any MTLTexture, depth: any MTLTexture, readableDepth: any MTLTexture)?
    private var passes = [MTL4RenderPassDescriptor?](repeating: nil, count: 4)

    init(device: any MTLDevice, width: Int, height: Int, mirror: Bool, samples: Int) throws {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false
        )
        descriptor.storageMode = .private
        descriptor.usage = [.renderTarget, .shaderRead]
        guard let image = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        descriptor.pixelFormat = .depth32Float
        descriptor.usage = .renderTarget
        descriptor.storageMode = .memoryless
        guard let depth = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        let readable = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .r32Float, width: width, height: height, mipmapped: false
        )
        readable.storageMode = .memoryless
        readable.usage = .renderTarget
        guard let readableDepth = device.makeTexture(descriptor: readable) else { throw LandscapeFailure.unavailable }
        requestedSamples = samples
        if samples > 1 {
            descriptor.textureType = .type2DMultisample
            descriptor.storageMode = .memoryless
            descriptor.sampleCount = samples
            descriptor.usage = .renderTarget
            let z = device.makeTexture(descriptor: descriptor)
            descriptor.pixelFormat = .rgba16Float
            readable.textureType = .type2DMultisample
            readable.sampleCount = samples
            if let z, let c = device.makeTexture(descriptor: descriptor), let r = device.makeTexture(descriptor: readable) {
                multisample = (c, z, r)
            } else { multisample = nil }
        } else { multisample = nil }
        color = image
        transientDepth = depth
        self.readableDepth = readableDepth
        self.width = width
        self.height = height
        self.device = device
        self.mirror = mirror
        color.label = mirror ? "Water reflection" : "Scene radiance"
        depth.label = mirror ? "Reflection depth" : "Scene depth"
        readableDepth.label = mirror ? "Reflection readable depth" : "Scene readable depth"
    }

    func depth(preserving: Bool) throws -> any MTLTexture {
        guard preserving else { return transientDepth }
        if let storedDepth { return storedDepth }
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .depth32Float, width: width, height: height, mipmapped: false
        )
        descriptor.storageMode = .private
        descriptor.usage = [.renderTarget, .shaderRead]
        guard let stored = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        stored.label = mirror ? "Reflection stored depth" : "Scene stored depth"
        storedDepth = stored
        return stored
    }

    func pass(antialias: Bool, preserveDepth: Bool) throws -> MTL4RenderPassDescriptor {
        let key = (antialias ? 1 : 0) | (preserveDepth ? 2 : 0)
        if let cached = passes[key] { return cached }
        let attached = try depth(preserving: preserveDepth)
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = color
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0)
        pass.colorAttachments[0].storeAction = .store
        pass.depthAttachment.texture = attached
        pass.depthAttachment.loadAction = .clear
        pass.depthAttachment.clearDepth = 1
        pass.depthAttachment.storeAction = preserveDepth ? .store : .dontCare
        pass.colorAttachments[1].texture = readableDepth
        pass.colorAttachments[1].loadAction = .clear
        pass.colorAttachments[1].clearColor = MTLClearColorMake(1, 1, 1, 1)
        pass.colorAttachments[1].storeAction = .dontCare
        if antialias, let samples = multisample {
            pass.colorAttachments[1].texture = samples.readableDepth
            pass.colorAttachments[0].texture = samples.color
            pass.colorAttachments[0].storeAction = .multisampleResolve
            pass.colorAttachments[0].resolveTexture = color
            pass.depthAttachment.texture = samples.depth
            if preserveDepth {
                pass.depthAttachment.storeAction = .multisampleResolve
                pass.depthAttachment.resolveTexture = attached
                pass.depthAttachment.depthResolveFilter = .min
            }
        }
        passes[key] = pass
        return pass
    }
}

final class LandscapeShadowMap: LandscapeTarget {
    let depth: any MTLTexture
    let size: Int
    let multisample: (color: any MTLTexture, depth: any MTLTexture, readableDepth: any MTLTexture)? = nil
    private let descriptor: MTL4RenderPassDescriptor

    init(device: any MTLDevice, size: Int) throws {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .depth32Float, width: size, height: size, mipmapped: false
        )
        descriptor.storageMode = .private
        descriptor.usage = [.renderTarget, .shaderRead]
        guard let depth = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        descriptor.storageMode = .memoryless
        descriptor.usage = .renderTarget
        descriptor.pixelFormat = .rgba16Float
        guard let color = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        descriptor.pixelFormat = .r32Float
        guard let readable = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        depth.label = "Pane shadow depth"
        let pass = MTL4RenderPassDescriptor()
        for (index, texture) in [color, readable].enumerated() {
            pass.colorAttachments[index].texture = texture
            pass.colorAttachments[index].loadAction = .dontCare
            pass.colorAttachments[index].storeAction = .dontCare
        }
        pass.depthAttachment.texture = depth
        pass.depthAttachment.loadAction = .clear
        pass.depthAttachment.clearDepth = 1
        self.depth = depth
        self.size = size
        self.descriptor = pass
    }

    func pass(antialias: Bool, preserveDepth: Bool) -> MTL4RenderPassDescriptor {
        descriptor.depthAttachment.storeAction = preserveDepth ? .store : .dontCare
        return descriptor
    }
}

struct LandscapeFences {
    let auxiliary: any MTLFence
    let main: any MTLFence
    let finish: any MTLFence

    init?(device: any MTLDevice) {
        guard let auxiliary = device.makeFence(), let main = device.makeFence(), let finish = device.makeFence() else {
            return nil
        }
        self.auxiliary = auxiliary
        self.main = main
        self.finish = finish
    }
}

final class LandscapeSlot {
    let fences: LandscapeFences
    let table: any MTL4ArgumentTable
    private let device: any MTLDevice
    private var constants: (any MTLBuffer)?
    private var scene: LandscapeSurface?
    private(set) var auxiliary: LandscapeSurface?
    private(set) var shadowMap: LandscapeShadowMap?

    private let samples: Int
    static let bufferBindings = 24
    static let textureBindings = 16

    init(device: any MTLDevice, samples: Int = 1) throws {
        self.samples = samples
        self.device = device
        guard let fences = LandscapeFences(device: device) else { throw LandscapeFailure.command }
        self.fences = fences
        let descriptor = MTL4ArgumentTableDescriptor()
        descriptor.maxBufferBindCount = Self.bufferBindings
        descriptor.maxTextureBindCount = Self.textureBindings
        descriptor.maxSamplerStateBindCount = Self.textureBindings
        descriptor.initializeBindings = true
        table = try device.makeArgumentTable(descriptor: descriptor)
    }

    func reservePacket(minWords: Int) throws -> (buffer: any MTLBuffer, words: Int) {
        let clampedWords = min(max(minWords, 16384), 4_194_304)
        let bytesNeeded = clampedWords * 4
        if (constants?.length ?? 0) < bytesNeeded {
            let length = min(((bytesNeeded + 65535) / 65536) * 65536, 4_194_304 * 4)
            guard let next = device.makeBuffer(length: length, options: .storageModeShared) else {
                throw LandscapeFailure.vertexData
            }
            constants = next
        }
        guard let constants else { throw LandscapeFailure.vertexData }
        return (constants, constants.length / 4)
    }

    func upload(_ data: UnsafeRawBufferPointer) throws -> any MTLBuffer {
        if (constants?.length ?? 0) < data.count {
            let length = ((data.count + 65535) / 65536) * 65536
            constants = device.makeBuffer(length: length, options: .storageModeShared)
        }
        guard let constants, let bytes = data.baseAddress else { throw LandscapeFailure.vertexData }
        constants.contents().copyMemory(from: bytes, byteCount: data.count)
        return constants
    }

    func preserve(_ image: any MTLTexture) {
        if scene?.color === image { scene = nil }
    }

    var resolvedDepthBytes: Int { scene?.resolvedDepthBytes ?? 0 }

    func discardAuxiliary() {
        auxiliary = nil
    }

    func shadowTarget(_ flight: MetalFlight, size: Int) throws -> LandscapeShadowMap {
        let map: LandscapeShadowMap
        if let existing = shadowMap, existing.size == size {
            map = existing
        } else {
            map = try LandscapeShadowMap(device: device, size: size)
            shadowMap = map
        }
        flight.keep(map)
        flight.residency.addAllocation(map.depth)
        return map
    }

    func discardShadow() {
        shadowMap = nil
    }

    enum Pass {
        case scene, reflection, storm
    }

    func target(_ flight: MetalFlight, width: Int, height: Int, pass: Pass, preserveDepth: Bool = false) throws -> LandscapeSurface {
        let mirror = pass != .scene
        let count = pass == .storm ? 1 : samples
        let surface: LandscapeSurface
        if let existing = mirror ? auxiliary : scene, existing.width == width, existing.height == height,
           existing.requestedSamples == count {
            surface = existing
        } else {
            surface = try LandscapeSurface(device: device, width: width, height: height, mirror: mirror, samples: count)
            if mirror { auxiliary = surface } else { scene = surface }
        }
        if mirror { flight.keep(surface) }
        flight.residency.addAllocation(surface.color)
        if preserveDepth { flight.residency.addAllocation(try surface.depth(preserving: true)) }
        return surface
    }
}
