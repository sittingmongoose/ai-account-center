import Metal
import MetalFX
import simd

final class TemporalGlass {
    private enum Failure: Error {
        case allocation, encoding
    }

    private struct Parameters {
        let previousFromCurrent: simd_float4x4
        let jitter: SIMD2<Float>
        let lastJitter: SIMD2<Float>
        let top: UInt32
        let reset: UInt32
    }

    private struct Frame {
        let output: any MTLTexture
        let constants: any MTLBuffer
        let table: any MTL4ArgumentTable
    }

    private struct Panel {
        let scaler: any MTL4FXTemporalScaler
        let colors: [any MTLTexture]
        let depth: any MTLTexture
        let motion: any MTLTexture
        let mask: any MTLTexture
        let frames: [Frame]

        init(device: any MTLDevice, compiler: any MTL4Compiler, width: Int, region: SIMD4<Int32>) throws {
            let height = Int(region.y)
            let descriptor = MTLFXTemporalScalerDescriptor()
            descriptor.inputWidth = width
            descriptor.inputHeight = height
            descriptor.outputWidth = Int(region.z)
            descriptor.outputHeight = Int(region.w)
            descriptor.colorTextureFormat = .rgba16Float
            descriptor.depthTextureFormat = .r32Float
            descriptor.motionTextureFormat = .rg16Float
            descriptor.outputTextureFormat = .rgba16Float
            descriptor.isReactiveMaskTextureEnabled = true
            descriptor.reactiveMaskTextureFormat = .r8Unorm
            descriptor.isJitteredMotionVectorsEnabled = false
            descriptor.isOutputResolutionMotionVectorsEnabled = false
            guard let fx = descriptor.makeTemporalScaler(device: device, compiler: compiler) else {
                throw Failure.allocation
            }
            fx.inputContentWidth = width
            fx.inputContentHeight = height
            fx.isDepthReversed = false
            fx.motionVectorScaleX = 1
            fx.motionVectorScaleY = 1
            fx.preExposure = 1
            scaler = fx

            func texture(_ format: MTLPixelFormat, _ usage: MTLTextureUsage, output: Bool = false) throws -> any MTLTexture {
                let spec = MTLTextureDescriptor.texture2DDescriptor(
                    pixelFormat: format, width: output ? Int(region.z) : width,
                    height: output ? Int(region.w) : height, mipmapped: false
                )
                spec.storageMode = .private
                spec.usage = usage.union(output ? .shaderRead : .shaderWrite)
                guard let texture = device.makeTexture(descriptor: spec) else { throw Failure.allocation }
                return texture
            }
            colors = try (0..<2).map { _ in try texture(.rgba16Float, fx.colorTextureUsage.union(.shaderRead)) }
            depth = try texture(.r32Float, fx.depthTextureUsage)
            motion = try texture(.rg16Float, fx.motionTextureUsage)
            mask = try texture(.r8Unorm, fx.reactiveMaskTextureUsage)
            let bindings = MTL4ArgumentTableDescriptor()
            bindings.maxTextureBindCount = 7
            bindings.maxBufferBindCount = 1
            frames = try (0..<3).map { _ in
                guard let buffer = device.makeBuffer(length: MemoryLayout<Parameters>.stride, options: .storageModeShared)
                else { throw Failure.allocation }
                let table = try device.makeArgumentTable(descriptor: bindings)
                table.setAddress(buffer.gpuAddress, index: 0)
                return Frame(output: try texture(.rgba16Float, fx.outputTextureUsage, output: true),
                             constants: buffer, table: table)
            }
        }
    }

    private let device: any MTLDevice
    private let compiler: (any MTL4Compiler)?
    private let pipeline: (any MTLComputePipelineState)?
    private var panels: [Panel] = []
    private var inFlight = [[Panel]](repeating: [], count: 3)
    private var layout: [SIMD4<Int32>] = []
    private var pending: SIMD2<Float>?
    private var previous: [simd_float4x4] = []
    private var lastJitter = SIMD2<Float>.zero
    private var phase = 0

    init(device: any MTLDevice, library: any MTLLibrary) throws {
        self.device = device
        guard device.supportsFamily(.metal4), MTLFXTemporalScalerDescriptor.supportsMetal4FX(device) else {
            compiler = nil
            pipeline = nil
            return
        }
        let compiler = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
        self.compiler = compiler
        let function = MTL4LibraryFunctionDescriptor()
        function.library = library
        function.name = "temporalGlassInputs"
        let descriptor = MTL4ComputePipelineDescriptor()
        descriptor.computeFunctionDescriptor = function
        pipeline = try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
    }

    private func restart() {
        previous.removeAll()
        lastJitter = .zero
        phase = 0
        pending = nil
    }

    func discard() {
        restart()
        panels = []
        layout = []
        inFlight = [[Panel]](repeating: [], count: 3)
    }

    func prepare(width: Int, regions: [SIMD4<Int32>], reset: Bool) -> SIMD2<Float>? {
        let changed = layout != regions || panels.first?.scaler.inputWidth != width
        if reset || pending != nil || changed { restart() }
        guard let compiler, (1...16_384).contains(width), (1...2).contains(regions.count) else { return nil }
        if changed {
            let minimum = MTLFXTemporalScalerDescriptor.supportedInputContentMinScale(device: device)
            let scales = minimum...MTLFXTemporalScalerDescriptor.supportedInputContentMaxScale(device: device)
            for r in regions {
                guard r.x >= 0, r.y > 0, Int(r.x) + Int(r.y) <= 16_384,
                      r.z <= 16_384, r.w <= 16_384,
                      scales.contains(Float(r.z) / Float(width)),
                      scales.contains(Float(r.w) / Float(r.y)) else { return nil }
            }
            if regions.count == 2 {
                let a = regions[0], b = regions[1]
                guard a.x + a.y <= b.x || b.x + b.y <= a.x else { return nil }
            }
            do {
                panels = try regions.enumerated().map { index, region in
                    if panels.indices.contains(index) {
                        let panel = panels[index]
                        if panel.scaler.inputWidth == width, panel.scaler.inputHeight == Int(region.y),
                           panel.scaler.outputWidth == Int(region.z), panel.scaler.outputHeight == Int(region.w) {
                            return panel
                        }
                    }
                    return try Panel(device: device, compiler: compiler, width: width, region: region)
                }
            } catch {
                return nil
            }
            layout = regions
        }
        func halton(_ base: Int) -> Float {
            var value: Float = -0.5
            var unit: Float = 1
            var index = phase + 1
            while index > 0 {
                unit /= Float(base)
                value += unit * Float(index % base)
                index /= base
            }
            return value
        }
        pending = SIMD2(halton(2), halton(3))
        return pending
    }

    private func readable(_ texture: any MTLTexture) -> Bool {
        texture.device === device && texture.textureType == .type2D &&
            !texture.isFramebufferOnly && texture.storageMode != .memoryless &&
            (texture.usage.isEmpty || texture.usage.contains(.shaderRead))
    }

    private func precise(_ matrix: simd_float4x4) -> simd_double4x4 {
        simd_double4x4(columns: (SIMD4(matrix[0]), SIMD4(matrix[1]), SIMD4(matrix[2]), SIMD4(matrix[3])))
    }

    func scale(
        commandBuffer: any MTL4CommandBuffer, residency: any MTLResidencySet, slot: Int,
        source: any MTLTexture, depth: any MTLTexture, regions: [SIMD4<Int32>],
        projections: [simd_float4x4], retain: ((Any) -> Void)? = nil
    ) throws -> [any MTLTexture]? {
        guard let jitter = pending, let pipeline, layout == regions, inFlight.indices.contains(slot),
              projections.count == panels.count, commandBuffer.device === device, residency.device === device,
              source.width == panels.first?.scaler.inputWidth, depth.width == source.width, depth.height == source.height,
              source.pixelFormat == .rgba16Float, depth.pixelFormat == .depth32Float,
              readable(source), readable(depth),
              regions.allSatisfy({ Int($0.x + $0.y) <= source.height }) else {
            restart()
            return nil
        }
        let reset = previous.isEmpty
        let write = phase % 2
        for (index, panel) in panels.enumerated() {
            let current = precise(projections[index])
            let determinant = current.determinant
            guard determinant.isFinite, determinant != 0 else {
                restart()
                return nil
            }
            let mapping = reset ? matrix_identity_double4x4 : precise(previous[index]) * current.inverse
            let transform = simd_float4x4(columns: (
                SIMD4(mapping[0]), SIMD4(mapping[1]), SIMD4(mapping[2]), SIMD4(mapping[3])
            ))
            guard (0..<4).allSatisfy({ column in (0..<4).allSatisfy { transform[column][$0].isFinite } }) else {
                restart()
                return nil
            }
            let params = Parameters(previousFromCurrent: transform, jitter: jitter, lastJitter: lastJitter,
                                    top: UInt32(regions[index].x), reset: reset ? 1 : 0)
            let frame = panel.frames[slot]
            frame.constants.contents().storeBytes(of: params, as: Parameters.self)
            residency.addAllocation(frame.constants)
            residency.addAllocation(frame.output)
            let textures = [source, depth, panel.colors[1 - write], panel.colors[write], panel.depth, panel.motion, panel.mask]
            for (binding, texture) in textures.enumerated() {
                frame.table.setTexture(texture.gpuResourceID, index: binding)
                residency.addAllocation(texture)
            }
        }

        guard let encoder = commandBuffer.makeComputeCommandEncoder() else {
            restart()
            throw Failure.encoding
        }
        if let retain { retain(panels) }
        else { inFlight[slot] = panels }
        encoder.barrier(afterQueueStages: .all, beforeStages: .dispatch, visibilityOptions: .device)
        encoder.setComputePipelineState(pipeline)
        for panel in panels {
            encoder.setArgumentTable(panel.frames[slot].table)
            encoder.dispatchThreads(threadsPerGrid: MTLSize(width: source.width, height: panel.depth.height, depth: 1),
                                    threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
        }
        encoder.barrier(afterStages: .dispatch, beforeQueueStages: .all, visibilityOptions: .device)
        encoder.endEncoding()
        for panel in panels {
            let fx = panel.scaler
            fx.colorTexture = panel.colors[write]
            fx.depthTexture = panel.depth
            fx.motionTexture = panel.motion
            fx.reactiveMaskTexture = panel.mask
            fx.outputTexture = panel.frames[slot].output
            fx.jitterOffsetX = jitter.x
            fx.jitterOffsetY = jitter.y
            fx.reset = reset
            fx.encode(commandBuffer: commandBuffer)
        }
        pending = nil
        previous = projections
        lastJitter = jitter
        phase = (phase + 1) % 32
        return panels.map { $0.frames[slot].output }
    }
}
