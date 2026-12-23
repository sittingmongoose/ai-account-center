import Metal
import Synchronization

struct LandscapeAttribute: Decodable, Hashable {
    let location: Int
    let size: Int
    let instance: Bool
    var bytes: String?
}

struct LandscapeStyle: Decodable, Hashable {
    let key: String
    let attributes: [LandscapeAttribute]
    let blend: String
    let depthTest: Bool
    let writesDepth: Bool
    let depthFunc: Int
    let primitive: String
    var volume = false
}

extension LandscapeStyle {
    private enum CodingKeys: CodingKey {
        case key, attributes, blend, depthTest, writesDepth, depthFunc, primitive, volume
    }

    init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        key = try values.decode(String.self, forKey: .key)
        attributes = try values.decode([LandscapeAttribute].self, forKey: .attributes)
        blend = try values.decode(String.self, forKey: .blend)
        depthTest = try values.decode(Bool.self, forKey: .depthTest)
        writesDepth = try values.decode(Bool.self, forKey: .writesDepth)
        depthFunc = try values.decodeIfPresent(Int.self, forKey: .depthFunc) ?? 3
        primitive = try values.decode(String.self, forKey: .primitive)
        volume = try values.decodeIfPresent(Bool.self, forKey: .volume) ?? false
    }
}

enum LandscapeRole: String, Decodable, Hashable {
    case chart, sign, air, light, land, frame, glass, stain

    var mark: Float? {
        switch self {
        case .sign: 2
        case .chart: 1.2
        case .land: 0.6
        case .air: 0
        case .frame, .glass: -0.8
        case .light, .stain: nil
        }
    }

    func fits(_ blend: String) -> Bool {
        switch self {
        case .chart, .land, .frame: blend == "opaque"
        case .sign, .air, .glass, .stain: blend == "alpha" || blend == "premultiplied"
        case .light: blend == "add" || blend == "premultipliedAdd"
        }
    }
}

struct LandscapeCostume: Hashable {
    let style: LandscapeStyle
    let role: LandscapeRole
}

struct LandscapePipeline {
    let state: any MTLRenderPipelineState
    let multisample: (any MTLRenderPipelineState)?
    let depth: any MTLDepthStencilState
    let volume: Bool
}

final class LandscapeWardrobe: Sendable {
    private let worn = Mutex<[LandscapeCostume: LandscapePipeline]>([:])

    subscript(costume: LandscapeCostume) -> LandscapePipeline? {
        get { worn.withLock { $0[costume] } }
        set { worn.withLock { $0[costume] = newValue } }
    }
}

final class LandscapePipelines {
    private enum Failure: Error {
        case attribute(LandscapeAttribute), blend(String), primitive(String), depthFunc(Int), depthState
    }

    private struct RenderKey: Hashable {
        let key: String
        let attributes: [LandscapeAttribute]
        let blend: String
        let topology: MTLPrimitiveTopologyClass
        let volume: Bool
        let writesDepth: Bool
        let role: LandscapeRole?
        var samples = 1
    }

    private struct DepthKey: Hashable {
        let compare: MTLCompareFunction
        let write: Bool
    }

    private static let comparisons: [MTLCompareFunction] = [
        .never, .always, .less, .lessEqual, .equal, .greaterEqual, .greater, .notEqual
    ]

    private let device: any MTLDevice
    private var compiler: (any MTL4Compiler)?
    private let library: any MTLLibrary
    private(set) var prepared: [LandscapeStyle: LandscapePipeline]
    private var states: [RenderKey: any MTLRenderPipelineState] = [:]
    private var depths: [DepthKey: any MTLDepthStencilState] = [:]
    private let wardrobe: LandscapeWardrobe

    let samples: Int

    init(device: any MTLDevice, library: any MTLLibrary, samples: Int = 1,
         prepared: [LandscapeStyle: LandscapePipeline] = [:], wardrobe: LandscapeWardrobe = LandscapeWardrobe()) throws {
        self.device = device
        self.prepared = prepared
        self.wardrobe = wardrobe
        self.samples = [2, 4].contains(samples) && device.supportsTextureSampleCount(samples) ? samples : 1
        self.library = library
    }

    func warmUp(_ styles: some Sequence<LandscapeStyle>) throws {
        for style in styles {
            prepared[style] = try pipeline(style)
        }
    }

    func pipeline(_ style: LandscapeStyle) throws -> LandscapePipeline {
        try prepared[style] ?? make(style, as: nil)
    }

    func pipeline(_ costume: LandscapeCostume) throws -> LandscapePipeline {
        if let ready = wardrobe[costume] { return ready }
        guard costume.role.fits(costume.style.blend) else { throw Failure.blend(costume.style.blend) }
        let made = try make(costume.style, as: costume.role)
        wardrobe[costume] = made
        return made
    }

    private func make(_ descriptor: LandscapeStyle, as role: LandscapeRole?) throws -> LandscapePipeline {
        let topology: MTLPrimitiveTopologyClass
        switch descriptor.primitive {
        case "triangle": topology = .unspecified
        case "point": topology = .point
        case "line", "strip": topology = .line
        default: throw Failure.primitive(descriptor.primitive)
        }
        guard Self.comparisons.indices.contains(descriptor.depthFunc) else {
            throw Failure.depthFunc(descriptor.depthFunc)
        }
        let depth = DepthKey(compare: descriptor.depthTest ? Self.comparisons[descriptor.depthFunc] : .always,
                             write: descriptor.writesDepth)
        let render = RenderKey(key: descriptor.key, attributes: descriptor.attributes, blend: descriptor.blend,
                               topology: topology, volume: descriptor.volume, writesDepth: depth.write, role: role)
        var multisample = render
        multisample.samples = samples
        return try LandscapePipeline(state: renderState(render),
                                     multisample: samples > 1 ? renderState(multisample) : nil,
                                     depth: depthState(depth), volume: descriptor.volume)
    }

    private func depthState(_ key: DepthKey) throws -> any MTLDepthStencilState {
        if let state = depths[key] { return state }
        let descriptor = MTLDepthStencilDescriptor()
        descriptor.depthCompareFunction = key.compare
        descriptor.isDepthWriteEnabled = key.write
        guard let state = device.makeDepthStencilState(descriptor: descriptor) else {
            throw Failure.depthState
        }
        depths[key] = state
        return state
    }

    private func renderState(_ key: RenderKey) throws -> any MTLRenderPipelineState {
        if let state = states[key] { return state }
        let descriptor = MTL4RenderPipelineDescriptor()
        descriptor.label = key.key
        descriptor.vertexFunctionDescriptor = function(key.key + "_v")
        descriptor.fragmentFunctionDescriptor = function(key.key + "_f")
        descriptor.vertexDescriptor = try vertexDescriptor(key.attributes)
        descriptor.inputPrimitiveTopology = key.topology
        descriptor.rasterSampleCount = key.samples
        let color: MTL4RenderPipelineColorAttachmentDescriptor = descriptor.colorAttachments[0]
        color.pixelFormat = .rgba16Float
        switch key.blend {
        case "opaque": color.blendingState = .disabled
        case "alpha", "add", "premultiplied", "premultipliedAdd":
            let additive = key.blend == "add" || key.blend == "premultipliedAdd"
            color.blendingState = .enabled
            color.sourceRGBBlendFactor = key.blend == "alpha" || key.blend == "add" ? .sourceAlpha : .one
            color.destinationRGBBlendFactor = additive ? .one : .oneMinusSourceAlpha
            color.sourceAlphaBlendFactor = .one
            color.destinationAlphaBlendFactor = additive || key.volume ? .one : .oneMinusSourceAlpha
        default: throw Failure.blend(key.blend)
        }
        if let role = key.role { dress(color, as: role) }
        let readableDepth: MTL4RenderPipelineColorAttachmentDescriptor = descriptor.colorAttachments[1]
        readableDepth.pixelFormat = .r32Float
        readableDepth.writeMask = key.writesDepth ? .red : []
        let state = try activeCompiler().makeRenderPipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        states[key] = state
        return state
    }

    private func dress(_ color: MTL4RenderPipelineColorAttachmentDescriptor, as role: LandscapeRole) {
        color.blendingState = .enabled
        switch role {
        case .chart, .land, .frame:
            color.sourceRGBBlendFactor = .one
            color.destinationRGBBlendFactor = .zero
            color.sourceAlphaBlendFactor = .blendAlpha
            color.destinationAlphaBlendFactor = .zero
        case .sign, .air, .glass:
            color.sourceAlphaBlendFactor = .blendAlpha
            color.destinationAlphaBlendFactor = .oneMinusSourceAlpha
        case .light, .stain:
            color.sourceAlphaBlendFactor = .zero
            color.destinationAlphaBlendFactor = .one
        }
    }

    private func activeCompiler() throws -> any MTL4Compiler {
        if let compiler { return compiler }
        let created = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
        compiler = created
        return created
    }

    private func function(_ name: String) -> MTL4LibraryFunctionDescriptor {
        let descriptor = MTL4LibraryFunctionDescriptor()
        descriptor.library = library
        descriptor.name = name
        return descriptor
    }

    private func vertexDescriptor(_ attributes: [LandscapeAttribute]) throws -> MTLVertexDescriptor {
        let descriptor = MTLVertexDescriptor()
        for attribute in attributes {
            let format: MTLVertexFormat
            switch (attribute.size, attribute.bytes) {
            case (1, nil): format = .float
            case (2, nil): format = .float2
            case (3, nil): format = .float3
            case (4, nil), (16, nil): format = .float4
            case (1, "unorm"): format = .ucharNormalized
            case (3, "snorm"): format = .char3Normalized
            case (3, "unorm"): format = .uchar3Normalized
            case (3, "uint"): format = .uchar3
            default: throw Failure.attribute(attribute)
            }
            let columns = attribute.size == 16 ? 4 : 1
            guard (0..<30).contains(attribute.location), attribute.location + columns <= 31 else {
                throw Failure.attribute(attribute)
            }
            let slot = 1 + attribute.location
            let layout: MTLVertexBufferLayoutDescriptor = descriptor.layouts[slot]
            layout.stride = attribute.size * (attribute.bytes == nil ? MemoryLayout<Float>.stride : 1)
            layout.stepFunction = attribute.instance ? .perInstance : .perVertex
            layout.stepRate = 1
            for column in 0..<columns {
                let input: MTLVertexAttributeDescriptor = descriptor.attributes[attribute.location + column]
                guard input.format == .invalid else { throw Failure.attribute(attribute) }
                input.format = format
                input.bufferIndex = slot
                input.offset = column * MemoryLayout<SIMD4<Float>>.stride
            }
        }
        return descriptor
    }
}
