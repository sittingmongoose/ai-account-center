import Metal

final class MetalFinish {
    private enum Failure: Error {
        case invalidFrame, allocation, encoding
    }

    private struct Parameters {
        let inputSize: SIMD2<Float>
        let inputY: Float
        let quality: Float
        let outputSize: SIMD2<Float>
        let outputY: Float
        let enhanced: UInt32
        let jitter: SIMD2<Float>
        let ceiling: Float
        let cinematic: Float
        let intensity: Float
    }

    private final class Frame {
        let table: any MTL4ArgumentTable
        let constants: any MTLBuffer
        var light = [[any MTLTexture]](repeating: [], count: 2)

        init(_ device: any MTLDevice) throws {
            let descriptor = MTL4ArgumentTableDescriptor()
            descriptor.maxBufferBindCount = 1
            descriptor.maxTextureBindCount = 5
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

        func prepare(_ panel: Int, width: Int, height: Int, residency: any MTLResidencySet) throws {
            if light[panel].first?.width != width || light[panel].first?.height != height {
                light[panel] = try [1, 2, 6].map { divisor in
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
            }
            for texture in light[panel] { residency.addAllocation(texture) }
        }
    }

    private let frames: [Frame]
    private let gather: any MTLComputePipelineState
    private let spread: any MTLComputePipelineState
    private let film: any MTLRenderPipelineState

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
        let descriptor = MTL4RenderPipelineDescriptor()
        descriptor.vertexFunctionDescriptor = function("finishTriangle")
        descriptor.fragmentFunctionDescriptor = function("finishFilm")
        descriptor.colorAttachments[0].pixelFormat = .rgba16Float
        film = try compiler.makeRenderPipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        frames = try (0..<3).map { _ in try Frame(device) }
    }

    func encode(
        commandBuffer: any MTL4CommandBuffer, residency: any MTLResidencySet, slot: Int,
        source: any MTLTexture, depth: any MTLTexture, regions: [SIMD4<Int32>],
        enhanced: [any MTLTexture]?, destination: any MTLTexture, limit: Float,
        cinematic: Bool, effects: Bool, quality: Float, jitter: SIMD2<Float> = .zero
    ) throws {
        guard frames.indices.contains(slot), (1...2).contains(regions.count),
              enhanced == nil || enhanced?.count == regions.count,
              jitter.x.isFinite, jitter.y.isFinite,
              depth.width == source.width, depth.height == source.height,
              source.pixelFormat == .rgba16Float, depth.pixelFormat == .depth32Float,
              destination.pixelFormat == .rgba16Float,
              regions.reduce(0, { $0 + Int($1.w) }) <= destination.height else { throw Failure.invalidFrame }

        let frame = frames[slot]
        let divisor = quality >= 0.88 ? 3 : 4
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
            let params = Parameters(
                inputSize: SIMD2(Float(source.width), Float(region.y)), inputY: Float(region.x), quality: quality,
                outputSize: SIMD2(Float(width), Float(height)), outputY: Float(top), enhanced: enhanced == nil ? 0 : 1,
                jitter: enhanced == nil ? .zero : jitter, ceiling: Float(ceiling), cinematic: cinematic ? 1 : 0,
                intensity: effects ? (cinematic ? 0.64 * 0.68 : 0.36) : 0
            )
            frame.constants.contents().storeBytes(of: params, toByteOffset: index * 256, as: Parameters.self)
            if effects {
                try frame.prepare(index, width: (source.width + divisor - 1) / divisor,
                                  height: (Int(region.y) + divisor - 1) / divisor, residency: residency)
            }
        }

        if effects {
            guard let encoder = commandBuffer.makeComputeCommandEncoder() else { throw Failure.encoding }
            if enhanced != nil {
                encoder.barrier(afterQueueStages: .all, beforeStages: .dispatch, visibilityOptions: .device)
            }
            encoder.setArgumentTable(frame.table)
            frame.table.setTexture(depth.gpuResourceID, index: 1)
            frame.table.setTexture(source.gpuResourceID, index: 3)
            for level in 0..<3 {
                if level > 0 {
                    encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
                }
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
        if enhanced != nil && !effects {
            encoder.barrier(afterQueueStages: .all, beforeStages: .fragment, visibilityOptions: .device)
        }
        encoder.setRenderPipelineState(film)
        encoder.setArgumentTable(frame.table, stages: .fragment)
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
            for level in 0..<3 {
                let texture = effects ? frame.light[index][level] : image
                frame.table.setTexture(texture.gpuResourceID, index: level + 1)
            }
            encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3)
        }
        encoder.endEncoding()
    }
}
