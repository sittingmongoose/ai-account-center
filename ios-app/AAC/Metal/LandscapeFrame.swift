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
    var resolve: LandscapeResolve = .native
    var adaptiveTemporal = false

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
        } else {
            regions = [SIMD4(0, Int32(self.height), Int32(width), Int32(height))]
        }
    }
}

final class LandscapeSurface {
    let color: any MTLTexture
    let depth: any MTLTexture

    let multisample: (color: any MTLTexture, depth: any MTLTexture)?

    init(device: any MTLDevice, width: Int, height: Int, mirror: Bool, samples: Int) throws {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false
        )
        descriptor.storageMode = .private
        descriptor.usage = [.renderTarget, .shaderRead]
        guard let image = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        descriptor.pixelFormat = .depth32Float
        if mirror {
            descriptor.usage = .renderTarget
            descriptor.storageMode = .memoryless
        }
        guard let depth = device.makeTexture(descriptor: descriptor) else { throw LandscapeFailure.unavailable }
        if !mirror && samples > 1 {
            descriptor.textureType = .type2DMultisample
            descriptor.storageMode = .memoryless
            descriptor.sampleCount = samples
            descriptor.usage = .renderTarget
            let z = device.makeTexture(descriptor: descriptor)
            descriptor.pixelFormat = .rgba16Float
            if let z, let c = device.makeTexture(descriptor: descriptor) {
                multisample = (c, z)
            } else { multisample = nil }
        } else { multisample = nil }
        color = image
        self.depth = depth
        color.label = mirror ? "Water reflection" : "Scene radiance"
        depth.label = mirror ? "Reflection depth" : "Scene depth"
    }
}

final class LandscapeSlot {
    let table: any MTL4ArgumentTable
    private let device: any MTLDevice
    private var constants: (any MTLBuffer)?
    private var surfaces: [Bool: LandscapeSurface] = [:]

    private let samples: Int

    init(device: any MTLDevice, samples: Int = 1) throws {
        self.samples = samples
        self.device = device
        let descriptor = MTL4ArgumentTableDescriptor()
        descriptor.maxBufferBindCount = 24
        descriptor.maxTextureBindCount = 16
        descriptor.maxSamplerStateBindCount = 16
        descriptor.initializeBindings = true
        table = try device.makeArgumentTable(descriptor: descriptor)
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
        if surfaces[false]?.color === image { surfaces[false] = nil }
    }

    var auxiliary: LandscapeSurface? { surfaces[true] }

    func discardAuxiliary() {
        surfaces[true] = nil
    }

    func target(_ flight: MetalFlight, width: Int, height: Int, mirror: Bool) throws -> LandscapeSurface {
        let existing = surfaces[mirror]
        if existing?.color.width != width || existing?.color.height != height {
            surfaces[mirror] = try LandscapeSurface(device: device, width: width, height: height, mirror: mirror, samples: samples)
        }
        guard let surface = surfaces[mirror] else { throw LandscapeFailure.unavailable }
        if mirror { flight.keep(surface) }
        flight.residency.addAllocation(surface.color)
        if surface.depth.storageMode != .memoryless { flight.residency.addAllocation(surface.depth) }
        return surface
    }
}
