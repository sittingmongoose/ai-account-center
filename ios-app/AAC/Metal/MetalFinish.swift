import Metal
import simd

final class MetalFinish {
    private enum Failure: Error {
        case invalidFrame, allocation, encoding
    }

    final class Exposure {
        let image: any MTLTexture
        let fields: [any MTLTexture]
        let regions: [SIMD4<Int32>]
        let outputHeight: Int

        init(image: any MTLTexture, regions: [SIMD4<Int32>], outputHeight: Int, fields: [any MTLTexture] = []) {
            self.image = image
            self.fields = fields
            self.regions = regions
            self.outputHeight = outputHeight
        }

        func matches(_ rows: [SIMD4<Int32>], height: Int) -> Bool {
            outputHeight == height && regions.count == rows.count && rows.indices.allSatisfy {
                regions[$0].z == rows[$0].z && regions[$0].w == rows[$0].w
            }
        }
    }

    private struct Parameters {
        let inputSize: SIMD2<Float>
        let inputY: Float
        let cavity: UInt32
        let outputSize: SIMD2<Float>
        let outputY: Float
        let enhanced: UInt32
        let jitter: SIMD2<Float>
        let ceiling: Float
        let cinematic: Float
        let intensity: Float
        let volume: UInt32
        let bend: SIMD4<Float>
        let viewer: SIMD4<Float>
        let dissolve: SIMD4<Float>
        let defocus: Float
        let captured: UInt32
    }

    private final class Frame {
        let table: any MTL4ArgumentTable
        let constants: any MTLBuffer
        var light = [[any MTLTexture]](repeating: [], count: 2)
        var haze = [[any MTLTexture]](repeating: [], count: 2)
        var shared = [false, false]

        init(_ device: any MTLDevice) throws {
            let descriptor = MTL4ArgumentTableDescriptor()
            descriptor.maxBufferBindCount = 1
            descriptor.maxTextureBindCount = 6
            descriptor.initializeBindings = true
            table = try device.makeArgumentTable(descriptor: descriptor)
            guard let buffer = device.makeBuffer(length: 512, options: .storageModeShared) else {
                throw Failure.allocation
            }
            constants = buffer
        }

        func bind(_ panel: Int) {
            table.setAddress(constants.gpuAddress + UInt64(panel * 256), index: 0)
        }

        func prepare(_ panel: Int, width: Int, height: Int, residency: any MTLResidencySet, focus: Bool = false) throws {
            let buffers = focus ? haze[panel] : light[panel]
            let reuse = !focus || !shared[panel]
            if focus { shared[panel] = false }
            if reuse && buffers.first?.width == width && buffers.first?.height == height {
                for texture in buffers { residency.addAllocation(texture) }
                return
            }
            let allocated = try (focus ? [1, 1] : [1, 2, 6]).map { divisor in
                let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                    pixelFormat: .rgba16Float, width: (width + divisor - 1) / divisor,
                    height: (height + divisor - 1) / divisor, mipmapped: false
                )
                descriptor.usage = [.shaderRead, .shaderWrite]
                descriptor.storageMode = .private
                guard let texture = constants.device.makeTexture(descriptor: descriptor) else {
                    throw Failure.allocation
                }
                return texture
            }
            if focus { haze[panel] = allocated } else { light[panel] = allocated }
            for texture in allocated { residency.addAllocation(texture) }
        }
    }

    private let frames: [Frame]
    private let gather: any MTLComputePipelineState
    private let spread: any MTLComputePipelineState
    private let aperture: any MTLComputePipelineState
    private let film, foldedGlow: any MTLRenderPipelineState

    init(device: any MTLDevice, library: any MTLLibrary) throws {
        let compiler = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
        func function(_ name: String) -> MTL4LibraryFunctionDescriptor {
            let descriptor = MTL4LibraryFunctionDescriptor()
            descriptor.library = library
            descriptor.name = name
            return descriptor
        }
        func compute(_ name: String) throws -> any MTLComputePipelineState {
            let descriptor = MTL4ComputePipelineDescriptor()
            descriptor.computeFunctionDescriptor = function(name)
            return try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        }
        gather = try compute("finishGather")
        spread = try compute("finishSpread")
        aperture = try compute("finishDefocus")
        let descriptor = MTL4RenderPipelineDescriptor()
        descriptor.vertexFunctionDescriptor = function("finishTriangle")
        descriptor.colorAttachments[0].pixelFormat = .rgba16Float
        func pipeline(folded: Bool) throws -> any MTLRenderPipelineState {
            var useGlow = folded
            let constants = MTLFunctionConstantValues()
            constants.setConstantValue(&useGlow, type: .bool, index: 0)
            let specialized = MTL4SpecializedFunctionDescriptor()
            specialized.functionDescriptor = function("finishFilm")
            specialized.constantValues = constants
            descriptor.fragmentFunctionDescriptor = specialized
            return try compiler.makeRenderPipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        }
        film = try pipeline(folded: false)
        foldedGlow = try pipeline(folded: true)
        frames = try (0..<3).map { _ in try Frame(device) }
    }

    static func needsDepth(effects: Bool, quality: Float) -> Bool {
        effects && quality >= 0.88
    }

    func capture(slot: Int, regions: [SIMD4<Int32>], height: Int) throws -> Exposure {
        let frame = frames[slot]
        let fields = regions.indices.compactMap { frame.haze[$0].first }
        guard fields.count == regions.count, let first = fields.first else { throw Failure.invalidFrame }
        for index in regions.indices { frame.shared[index] = true }
        return Exposure(image: first, regions: regions, outputHeight: height, fields: fields)
    }

    func encode(
        commandBuffer: any MTL4CommandBuffer, residency: any MTLResidencySet, slot: Int,
        source: any MTLTexture, depth: any MTLTexture, regions: [SIMD4<Int32>],
        enhanced: [any MTLTexture]?, destination: any MTLTexture, limit: Float,
        cinematic: Bool, effects: Bool, quality: Float, jitter: SIMD2<Float> = .zero,
        bend: simd_float4x4? = nil, volume: Bool = false,
        outgoing: Exposure? = nil, remaining: Float = 0, defocus: Float = 0
    ) throws {
        guard frames.indices.contains(slot), (1...2).contains(regions.count),
              enhanced == nil || enhanced?.count == regions.count,
              jitter.x.isFinite, jitter.y.isFinite,
              depth.width == source.width, depth.height == source.height,
              source.pixelFormat == .rgba16Float, depth.pixelFormat == .depth32Float,
              destination.pixelFormat == .rgba16Float,
              regions.reduce(0, { $0 + Int($1.w) }) <= destination.height else { throw Failure.invalidFrame }

        if let outgoing {
            guard outgoing.image !== source, outgoing.image.pixelFormat == .rgba16Float,
                  outgoing.matches(regions, height: destination.height), (0...1).contains(remaining) else { throw Failure.invalidFrame }
            if outgoing.fields.isEmpty {
                guard outgoing.regions.allSatisfy({ $0.x >= 0 && $0.y > 0 && Int($0.x) + Int($0.y) <= outgoing.image.height }) else { throw Failure.invalidFrame }
                residency.addAllocation(outgoing.image)
            } else {
                guard outgoing.fields.count == regions.count else { throw Failure.invalidFrame }
                for texture in outgoing.fields { residency.addAllocation(texture) }
            }
        }
        guard (0...1).contains(defocus) else { throw Failure.invalidFrame }
        let focus = outgoing != nil && remaining > 0 || defocus > 0
        let frame = frames[slot]
        let cavity = Self.needsDepth(effects: effects, quality: quality)
        let divisor = cavity ? 3 : 4
        let headroom = limit.isFinite ? min(max(limit, 1), Float(Float16.greatestFiniteMagnitude)) : 1
        let rounded = Float16(headroom)
        let ceiling = Float(rounded) > headroom ? rounded.nextDown : rounded
        residency.addAllocation(frame.constants)
        for (index, region) in regions.enumerated() {
            let width = Int(region.z), height = Int(region.w)
            guard region.x >= 0, region.y > 0, Int(region.x) + Int(region.y) <= source.height,
                  width > 0, width <= destination.width, height > 0 else { throw Failure.invalidFrame }
            if let image = enhanced?[index],
               image.width != width || image.height != height || image.pixelFormat != .rgba16Float {
                throw Failure.invalidFrame
            }
            let top = index == 0 ? 0 : destination.height - height
            let old = outgoing?.regions[index]
            let params = Parameters(
                inputSize: SIMD2(Float(source.width), Float(region.y)), inputY: Float(region.x), cavity: cavity ? 1 : 0,
                outputSize: SIMD2(Float(width), Float(height)), outputY: Float(top), enhanced: enhanced == nil ? 0 : 1,
                jitter: enhanced == nil ? .zero : jitter, ceiling: Float(ceiling), cinematic: cinematic ? 1 : 0,
                intensity: effects ? (cinematic ? 0.64 * 0.68 : 0.36) : 0, volume: volume ? 1 : 0,
                bend: bend?[index * 2] ?? .zero, viewer: bend?[index * 2 + 1] ?? .zero,
                dissolve: SIMD4(outgoing == nil ? 0 : remaining, Float(old?.x ?? 0), Float(old?.y ?? 0), Float(destination.height)),
                defocus: defocus, captured: outgoing?.fields.isEmpty == false ? 1 : 0
            )
            frame.constants.contents().storeBytes(of: params, toByteOffset: index * 256, as: Parameters.self)
            if focus {
                let fieldWidth = min((width + 1) / 2, 150)
                let fieldHeight = max(1, min(256, (height * fieldWidth + width / 2) / width))
                try frame.prepare(index, width: fieldWidth, height: fieldHeight, residency: residency, focus: true)
            }
            if effects {
                try frame.prepare(index, width: (source.width + divisor - 1) / divisor,
                                  height: (Int(region.y) + divisor - 1) / divisor, residency: residency)
            }
        }

        if effects || focus {
            guard let encoder = commandBuffer.makeComputeCommandEncoder() else { throw Failure.encoding }
            if enhanced != nil || outgoing != nil {
                encoder.barrier(afterQueueStages: .all, beforeStages: .dispatch, visibilityOptions: .device)
            }
            encoder.setArgumentTable(frame.table)
            frame.table.setTexture(depth.gpuResourceID, index: 1)
            frame.table.setTexture(source.gpuResourceID, index: 3)
            frame.table.setTexture((outgoing?.image ?? source).gpuResourceID, index: 5)
            for level in 0..<(effects ? 3 : 2) {
                if level > 0 {
                    encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
                }
                if focus && level < 2 {
                    encoder.setComputePipelineState(level == 0 ? aperture : spread)
                    for index in regions.indices {
                        if let outgoing, !outgoing.fields.isEmpty {
                            frame.table.setTexture(outgoing.fields[index].gpuResourceID, index: 5)
                        }
                        let field = frame.haze[index]
                        let output = field[level]
                        frame.bind(index)
                        frame.table.setTexture((level == 0 ? source : field[0]).gpuResourceID, index: 0)
                        frame.table.setTexture(output.gpuResourceID, index: 2)
                        encoder.dispatchThreads(threadsPerGrid: MTLSize(width: output.width, height: output.height, depth: 1),
                                                threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
                    }
                }
                if !effects { continue }
                encoder.setComputePipelineState(level == 0 ? gather : spread)
                for index in regions.indices {
                    let light = frame.light[index]
                    let input = level == 0 ? (enhanced?[index] ?? source) : light[level - 1]
                    let output = light[level]
                    frame.bind(index)
                    frame.table.setTexture(input.gpuResourceID, index: 0)
                    frame.table.setTexture(output.gpuResourceID, index: 2)
                    encoder.dispatchThreads(threadsPerGrid: MTLSize(width: output.width, height: output.height, depth: 1),
                                            threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
                }
            }
            encoder.barrier(afterStages: .dispatch, beforeQueueStages: .fragment, visibilityOptions: .device)
            encoder.endEncoding()
        }

        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = destination
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0)
        pass.colorAttachments[0].storeAction = .store
        guard let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: pass) else { throw Failure.encoding }
        if outgoing != nil || enhanced != nil && !effects {
            encoder.barrier(afterQueueStages: .all, beforeStages: .fragment, visibilityOptions: .device)
        }
        let glowing = effects && !focus && regions.count == 2 &&
            (bend?.columns.0.x ?? 0) > 0 && (bend?.columns.2.x ?? 0) > 0
        encoder.setRenderPipelineState(glowing ? foldedGlow : film)
        encoder.setArgumentTable(frame.table, stages: [.vertex, .fragment])
        frame.table.setTexture(source.gpuResourceID, index: 4)
        for (index, region) in regions.enumerated() {
            let width = Int(region.z), height = Int(region.w)
            let top = index == 0 ? 0 : destination.height - height
            encoder.setViewport(MTLViewport(originX: 0, originY: Double(top), width: Double(width),
                                            height: Double(height), znear: 0, zfar: 1))
            encoder.setScissorRect(MTLScissorRect(x: 0, y: top, width: width, height: height))
            frame.bind(index)
            let image = enhanced?[index] ?? source
            frame.table.setTexture(image.gpuResourceID, index: 0)
            frame.table.setTexture((focus ? frame.haze[index][1] : source).gpuResourceID, index: 5)
            for level in 0..<3 {
                let texture = effects ? frame.light[index][level] : image
                frame.table.setTexture(texture.gpuResourceID, index: level + 1)
            }
            if bend != nil {
                encoder.drawPrimitives(primitiveType: .triangleStrip, vertexStart: 0, vertexCount: 20)
            } else {
                encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3)
            }
        }
        encoder.endEncoding()
    }
}
