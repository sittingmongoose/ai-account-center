import Metal

final class GradeRenderer {
    private final class Slot {
        let table: any MTL4ArgumentTable
        let constants: any MTLBuffer
        let source, depth: any MTLTexture

        init(device: any MTLDevice, width: Int, height: Int) throws {
            let arguments = MTL4ArgumentTableDescriptor()
            arguments.maxBufferBindCount = 3
            arguments.maxTextureBindCount = 1
            arguments.initializeBindings = true
            table = try device.makeArgumentTable(descriptor: arguments)
            let image = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: width,
                                                               height: height, mipmapped: false)
            image.storageMode = .private
            image.usage = [.renderTarget, .shaderRead]
            guard let source = device.makeTexture(descriptor: image),
                  let constants = device.makeBuffer(length: 25 * 256, options: .storageModeShared)
            else { throw GradeFailure.unavailable }
            self.source = source
            self.constants = constants
            image.pixelFormat = .depth32Float
            guard let depth = device.makeTexture(descriptor: image) else { throw GradeFailure.unavailable }
            self.depth = depth
        }
    }

    private let device: any MTLDevice
    private let patch: any MTLRenderPipelineState
    private let reference: [any MTLRenderPipelineState]
    private let finish: MetalFinish?
    private let trial: GradeTrial
    private var slots = [Int: Slot]()

    init(device: any MTLDevice, library: any MTLLibrary, trial: GradeTrial) throws {
        self.device = device
        self.trial = trial
        let compiler = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
        func function(_ name: String) -> MTL4LibraryFunctionDescriptor {
            let descriptor = MTL4LibraryFunctionDescriptor()
            descriptor.library = library
            descriptor.name = name
            return descriptor
        }
        func pipeline(_ metered: Bool?) throws -> any MTLRenderPipelineState {
            let descriptor = MTL4RenderPipelineDescriptor()
            descriptor.vertexFunctionDescriptor = function("gradeTriangle")
            descriptor.colorAttachments[0].pixelFormat = .rgba16Float
            descriptor.colorAttachments[0].blendingState = .disabled
            if var metered {
                let constants = MTLFunctionConstantValues()
                constants.setConstantValue(&metered, type: .bool, index: 1)
                let specialized = MTL4SpecializedFunctionDescriptor()
                specialized.functionDescriptor = function("gradeReference")
                specialized.constantValues = constants
                descriptor.fragmentFunctionDescriptor = specialized
            } else {
                descriptor.fragmentFunctionDescriptor = function("gradePatch")
            }
            return try compiler.makeRenderPipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        }
        patch = try pipeline(nil)
        switch trial.mode {
        case .bypass:
            reference = [try pipeline(false), try pipeline(true)]
            finish = nil
        case .graded:
            reference = []
            finish = try MetalFinish(device: device, library: library, metering: true)
        }
    }

    func encode(_ flight: MetalFlight, destination: any MTLTexture, patterns: [GradePatch], limit: Float,
                meter: MetalFinish.Meter?) throws {
        let width = destination.width
        let height = destination.height
        let pane = height / 2
        guard width >= 24, pane >= 8, height.isMultiple(of: 2), destination.pixelFormat == .rgba16Float,
              (1...24).contains(patterns.count), patterns.allSatisfy({
                  $0.x >= 0 && $0.y >= 0 && $0.width > 0 && $0.height > 0 &&
                  $0.x + $0.width <= width && $0.y + $0.height <= pane
              }) else { throw GradeFailure.invalid("sheet") }
        if let meter, meter.width != width || meter.height != height { throw GradeFailure.invalid("meter") }
        let slot = try slots[flight.slot] ?? Slot(device: device, width: width, height: height)
        guard slot.source.width == width, slot.source.height == height else { throw GradeFailure.invalid("resize") }
        slots[flight.slot] = slot
        flight.keep(self)
        if let meter { flight.keep(meter) }
        let residency = flight.residency
        residency.addAllocation(slot.source)
        residency.addAllocation(slot.depth)
        residency.addAllocation(slot.constants)
        let policy = SIMD4<Float>(MetalFinish.halfLimit(limit), 0, 0, 0)
        slot.constants.contents().storeBytes(of: policy, as: SIMD4<Float>.self)
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = slot.source
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1)
        pass.colorAttachments[0].storeAction = .store
        pass.depthAttachment.texture = slot.depth
        pass.depthAttachment.loadAction = .clear
        pass.depthAttachment.clearDepth = 1
        pass.depthAttachment.storeAction = trial.mode == .graded && trial.effects ? .store : .dontCare
        guard let encoder = flight.commandBuffer.makeRenderCommandEncoder(descriptor: pass) else { throw GradeFailure.encoding }
        encoder.setRenderPipelineState(patch)
        encoder.setArgumentTable(slot.table, stages: .fragment)
        for (i, cell) in patterns.enumerated() {
            let offset = (i + 1) * 256
            slot.constants.contents().storeBytes(of: SIMD4<Float>(cell.rgb, 1), toByteOffset: offset, as: SIMD4<Float>.self)
            slot.table.setAddress(slot.constants.gpuAddress + UInt64(offset), index: 0)
            for side in 0..<2 where trial.panes.active(side) {
                encoder.setScissorRect(MTLScissorRect(x: cell.x, y: side * pane + cell.y, width: cell.width, height: cell.height))
                encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3)
            }
        }
        encoder.barrier(afterStages: .fragment, beforeQueueStages: [.fragment, .dispatch], visibilityOptions: .device)
        encoder.endEncoding()

        if let finish {
            let origins = trial.panes == .both ? [0, 0] : [0, pane]
            let regions: [SIMD4<Int32>] = origins.map { SIMD4(Int32($0), Int32(pane), Int32(width), Int32(pane)) }
            try finish.encode(commandBuffer: flight.commandBuffer, residency: residency, slot: flight.slot,
                              source: slot.source, depth: slot.depth, regions: regions, enhanced: nil,
                              destination: destination, limit: limit, cinematic: trial.cinematic ? 1 : 0,
                              effects: trial.effects, quality: 1, joined: false, meter: meter)
        } else {
            let view = MTL4RenderPassDescriptor()
            view.colorAttachments[0].texture = destination
            view.colorAttachments[0].loadAction = .dontCare
            view.colorAttachments[0].storeAction = .store
            guard let encoder = flight.commandBuffer.makeRenderCommandEncoder(descriptor: view) else { throw GradeFailure.encoding }
            encoder.setRenderPipelineState(reference[meter == nil ? 0 : 1])
            slot.table.setAddress(slot.constants.gpuAddress, index: 0)
            slot.table.setTexture(slot.source.gpuResourceID, index: 0)
            meter?.bind(slot.table, residency)
            encoder.setArgumentTable(slot.table, stages: .fragment)
            encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3)
            encoder.endEncoding()
        }
    }
}
