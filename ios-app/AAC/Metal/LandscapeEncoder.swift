import Metal
import simd

struct LandscapeEncoder {
    private let flight: MetalFlight
    private let table: any MTL4ArgumentTable
    private let slot: LandscapeSlot
    private let data: LandscapeData
    private let packet: any MTLBuffer
    private let mirrorSampler: any MTLSamplerState
    private let body: UnsafeBufferPointer<UInt32>
    private var mirror: LandscapeSurface?
    private var offset = 4
    private var antialias = false
    private(set) var draws = 0
    private(set) var triangles = 0
    private(set) var projections: [simd_float4x4] = []

    init(flight: MetalFlight, slot: LandscapeSlot, packet: any MTLBuffer, count: Int,
         data: LandscapeData, mirrorSampler: any MTLSamplerState) throws {
        self.slot = slot
        self.flight = flight
        self.table = slot.table
        self.packet = packet
        self.data = data
        self.mirrorSampler = mirrorSampler
        body = UnsafeBufferPointer(start: packet.contents().assumingMemoryBound(to: UInt32.self), count: count)
        guard count >= 4, body[1] == count, (1...3).contains(body[0]) else { throw LandscapeFailure.command }
    }

    private mutating func begin(_ surface: LandscapeSurface, reflection: Bool) throws -> any MTL4RenderCommandEncoder {
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = surface.color
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0)
        pass.colorAttachments[0].storeAction = .store
        pass.depthAttachment.texture = surface.depth
        pass.depthAttachment.loadAction = .clear
        pass.depthAttachment.clearDepth = 1
        pass.depthAttachment.storeAction = reflection ? .dontCare : .store
        if antialias, let samples = surface.multisample {
            pass.colorAttachments[0].texture = samples.color
            pass.colorAttachments[0].storeAction = .multisampleResolve
            pass.colorAttachments[0].resolveTexture = surface.color
            pass.depthAttachment.texture = samples.depth
            pass.depthAttachment.storeAction = .multisampleResolve
            pass.depthAttachment.resolveTexture = surface.depth
            pass.depthAttachment.depthResolveFilter = .min
        }
        guard let encoder = flight.commandBuffer.makeRenderCommandEncoder(descriptor: pass) else {
            throw LandscapeFailure.command
        }
        encoder.label = reflection ? "Water reflections" : "Calibrated landscape"
        encoder.barrier(afterQueueStages: [.blit, .fragment], beforeStages: [.vertex, .fragment], visibilityOptions: .device)
        encoder.setArgumentTable(table, stages: [.vertex, .fragment])
        return encoder
    }

    mutating func encode(_ input: LandscapeFrame) throws -> LandscapeSurface {
        let target = try slot.target(flight, width: input.width, height: input.height, mirror: false)
        flight.residency.addAllocation(packet)
        let includesMirror = body[0] == input.regions.count + 1
        if includesMirror {
            guard body.count >= offset + 24, body[offset] == 1, [384, 640].contains(body[offset+1]),
                  body[offset+2] * 8 == body[offset+1] * 5 else { throw LandscapeFailure.command }
            let image = try slot.target(flight, width: Int(body[offset+1]), height: Int(body[offset+2]), mirror: true)
            let reflection = try begin(image, reflection: true)
            defer { reflection.endEncoding() }
            try pass(reflection, region: SIMD4(0, Int32(image.color.height), 0, 0), width: image.color.width, reflection: true)
            reflection.barrier(afterStages: .fragment, beforeQueueStages: .fragment, visibilityOptions: .device)
            mirror = image
        }
        antialias = input.antialias && target.multisample != nil
        let encoder = try begin(target, reflection: false)
        defer { encoder.endEncoding() }
        for region in input.regions {
            try pass(encoder, region: region, width: input.width, reflection: false)
        }
        guard offset == body.count else { throw LandscapeFailure.command }
        encoder.barrier(afterStages: .fragment, beforeQueueStages: .all, visibilityOptions: .device)
        return target
    }

    private mutating func pass(_ encoder: any MTL4RenderCommandEncoder, region: SIMD4<Int32>,
                               width: Int, reflection: Bool) throws {
        guard offset + 24 <= body.count, body[offset] == (reflection ? 1 : 0), body[offset+1] == width,
              body[offset+2] == region.y, body[offset+3] == region.x else { throw LandscapeFailure.invalidFrame }
        encoder.setViewport(MTLViewport(originX: 0, originY: Double(region.x), width: Double(width),
                                        height: Double(region.y), znear: 0, zfar: 1))
        encoder.setScissorRect(MTLScissorRect(x: 0, y: Int(region.x), width: width, height: Int(region.y)))
        if !reflection {
            let matrix = packet.contents().load(fromByteOffset: (offset + 8) * 4, as: simd_float4x4.self)
            projections.append(matrix)
        }
        let count = Int(body[offset+4])
        offset += 24
        for _ in 0..<count { try draw(encoder) }
    }

    private mutating func draw(_ encoder: any MTL4RenderCommandEncoder) throws {
        guard offset + 6 <= body.count else { throw LandscapeFailure.command }
        let draw = try data.draw(Int(body[offset]))
        let first = Int(body[offset+1])
        let count = Int(body[offset+2])
        let instances = Int(body[offset+3])
        let cull = body[offset+4]
        let flipped = body[offset+5] != 0
        offset += 6
        guard offset + draw.textures.count <= body.count else { throw LandscapeFailure.command }
        let state: any MTLRenderPipelineState
        if antialias {
            guard let msaa = draw.pipeline.multisample else { throw LandscapeFailure.command }
            state = msaa
        } else { state = draw.pipeline.state }
        flight.residency.addAllocation(state)
        encoder.setRenderPipelineState(state)
        encoder.setDepthStencilState(draw.pipeline.depth)
        encoder.setFrontFacing(flipped ? .clockwise : .counterClockwise)
        encoder.setCullMode(cull == 1 ? .back : cull == 2 ? .front : .none)
        for attribute in draw.attributes {
            let buffer = try data.buffer(attribute.buffer)
            flight.residency.addAllocation(buffer)
            table.setAddress(buffer.gpuAddress, index: attribute.slot)
        }
        for binding in draw.textures {
            let id = Int(body[offset])
            offset += 1
            if id == 0 {
                guard let mirror else { throw LandscapeFailure.missingImage }
                table.setTexture(mirror.color.gpuResourceID, index: binding)
                table.setSamplerState(mirrorSampler.gpuResourceID, index: binding)
            } else {
                let image = try data.image(id)
                flight.residency.addAllocation(image.texture)
                flight.keep(image.sampler)
                table.setTexture(image.texture.gpuResourceID, index: binding)
                table.setSamplerState(image.sampler.gpuResourceID, index: binding)
            }
        }
        offset = (offset + 3) & ~3
        guard offset + draw.uniforms <= body.count else { throw LandscapeFailure.command }
        if draw.uniforms > 0 { table.setAddress(packet.gpuAddress + UInt64(offset * 4), index: 0) }
        offset += draw.uniforms
        if draw.index > 0 {
            let indices = try data.buffer(draw.index)
            guard (first + count) * 4 <= indices.length else { throw LandscapeFailure.vertexLayout }
            flight.residency.addAllocation(indices)
            encoder.drawIndexedPrimitives(primitiveType: draw.primitive, indexCount: count, indexType: .uint32,
                indexBuffer: indices.gpuAddress + UInt64(first*4), indexBufferLength: indices.length - first * 4,
                instanceCount: instances)
        } else {
            encoder.drawPrimitives(primitiveType: draw.primitive, vertexStart: first, vertexCount: count, instanceCount: instances)
        }
        draws += 1
        if draw.primitive == .triangle { triangles += count / 3 * instances }
    }
}
