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
    private var planar: LandscapeSurface?
    private var offset = 4
    private var nativeResolve = false
    private var antialias = false
    private(set) var draws = 0
    private(set) var triangles = 0
    private(set) var bend: simd_float4x4?
    private(set) var volume = false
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

    private var pipeline: (any MTLRenderPipelineState)?
    private var depth: (any MTLDepthStencilState)?
    private var winding: Bool?
    private var culling: UInt32?
    private var textures = SIMD16<Int32>(repeating: -1)

    private mutating func begin(_ surface: LandscapeSurface, label: String, preserveDepth: Bool = false) throws -> any MTL4RenderCommandEncoder {
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = surface.color
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0)
        pass.colorAttachments[0].storeAction = .store
        pass.depthAttachment.texture = surface.depth
        pass.depthAttachment.loadAction = .clear
        pass.depthAttachment.clearDepth = 1
        pass.depthAttachment.storeAction = preserveDepth ? .store : .dontCare
        if antialias, let samples = surface.multisample {
            pass.colorAttachments[0].texture = samples.color
            pass.colorAttachments[0].storeAction = .multisampleResolve
            pass.colorAttachments[0].resolveTexture = surface.color
            pass.depthAttachment.texture = samples.depth
            if preserveDepth {
                pass.depthAttachment.storeAction = .multisampleResolve
                pass.depthAttachment.resolveTexture = surface.depth
                pass.depthAttachment.depthResolveFilter = .min
            }
        }
        guard let encoder = flight.commandBuffer.makeRenderCommandEncoder(descriptor: pass) else {
            throw LandscapeFailure.command
        }
        pipeline = nil
        depth = nil
        winding = nil
        culling = nil
        textures = SIMD16(repeating: -1)
        encoder.label = label
        encoder.barrier(afterQueueStages: nativeResolve ? .blit : [.blit, .fragment],
                        beforeStages: [.vertex, .fragment], visibilityOptions: .device)
        encoder.setArgumentTable(table, stages: [.vertex, .fragment])
        return encoder
    }

    mutating func encode(_ input: LandscapeFrame, preserveDepth: Bool,
                         timestamps: (any MTL4CounterHeap)?) throws -> LandscapeSurface {
        nativeResolve = input.resolve == .native
        let target = try slot.target(flight, width: input.width, height: input.height, mirror: false)
        try data.attach(to: flight)
        flight.residency.addAllocation(packet)
        let includesMirror = body[0] == input.regions.count + 1
        let stormPass = body[3] & 1 != 0
        guard body[3] <= 3, body[0] == input.regions.count || (includesMirror && !stormPass) else {
            throw LandscapeFailure.command
        }
        if body[3] & 2 != 0 {
            guard input.regions.count == 2, body.count >= 20 else { throw LandscapeFailure.command }
            let curve = packet.contents().load(fromByteOffset: 16, as: simd_float4x4.self)
            for pane in 0..<2 {
                let shape = curve[2*pane], view = curve[2*pane+1]
                guard (0..<4).allSatisfy({ shape[$0].isFinite && view[$0].isFinite }),
                      shape.x > 0, shape.x <= 12, shape.y > 0, shape.y <= shape.x,
                      shape.z > shape.y, shape.z > shape.w, view.z >= 70, view.w == (pane == 0 ? 1 : -1)
                else { throw LandscapeFailure.command }
            }
            bend = curve
            offset = 20
        }
        if includesMirror {
            guard body.count >= offset + 24, body[offset] == 1, [384, 640].contains(body[offset+1]),
                  body[offset+2] * 8 == body[offset+1] * 5 else { throw LandscapeFailure.command }
            let image = try slot.target(flight, width: Int(body[offset+1]), height: Int(body[offset+2]), mirror: true)
            let reflection = try begin(image, label: "Water reflections")
            defer { reflection.endEncoding() }
            try pass(reflection, region: SIMD4(0, Int32(image.color.height), 0, 0), width: image.color.width, reflection: true)
            reflection.barrier(afterStages: .fragment, beforeQueueStages: .fragment, visibilityOptions: .device)
            planar = image
        } else if stormPass {
            try storm(input)
        } else {
            slot.discardAuxiliary()
        }
        if let timestamps { flight.commandBuffer.writeTimestamp(counterHeap: timestamps, index: 1) }
        antialias = input.antialias && target.multisample != nil
        let encoder = try begin(target, label: "Calibrated landscape", preserveDepth: preserveDepth)
        defer { encoder.endEncoding() }
        for region in input.regions {
            try pass(encoder, region: region, width: input.width, reflection: false)
        }
        guard offset == body.count else { throw LandscapeFailure.command }
        encoder.barrier(afterStages: .fragment, beforeQueueStages: nativeResolve ? [.fragment, .dispatch] : .all,
                        visibilityOptions: .device)
        return target
    }

    private mutating func storm(_ input: LandscapeFrame) throws {
        let width = (input.width + 1) / 2
        let height = (input.height + 1) / 2 + 1
        let image = try slot.target(flight, width: width, height: height, mirror: true)
        let encoder = try begin(image, label: "Storm radiance")
        defer { encoder.endEncoding() }
        for region in input.regions {
            try validate(region, width: input.width, reflection: false)
            let start = Int(body[offset+5])
            let end = Int(body[offset+6])
            let next = Int(body[offset+7])
            guard next >= offset + 24, next <= body.count, next % 4 == 0 else { throw LandscapeFailure.command }
            if start != 0 || end != 0 {
                guard start >= offset + 24, start % 4 == 0, start + 8 <= end, end + 8 <= next,
                      body[offset+4] >= 2 else { throw LandscapeFailure.command }
                let rows = (Int(region.y) + 1) / 2
                viewport(encoder, width: width, height: rows, top: region.x == 0 ? 0 : height - rows)
                offset = start
                try draw(encoder)
                guard offset == end else { throw LandscapeFailure.command }
            }
            offset = next
        }
        guard offset == body.count else { throw LandscapeFailure.command }
        offset = bend == nil ? 4 : 20
        encoder.barrier(afterStages: .fragment, beforeQueueStages: .fragment, visibilityOptions: .device)
        planar = image
    }

    private func validate(_ region: SIMD4<Int32>, width: Int, reflection: Bool) throws {
        guard offset + 24 <= body.count, body[offset] == (reflection ? 1 : 0), body[offset+1] == width,
              body[offset+2] == region.y, body[offset+3] == region.x else { throw LandscapeFailure.invalidFrame }
    }

    private func viewport(_ encoder: any MTL4RenderCommandEncoder, width: Int, height: Int, top: Int) {
        encoder.setViewport(MTLViewport(originX: 0, originY: Double(top), width: Double(width),
                                        height: Double(height), znear: 0, zfar: 1))
        encoder.setScissorRect(MTLScissorRect(x: 0, y: top, width: width, height: height))
    }

    private mutating func pass(_ encoder: any MTL4RenderCommandEncoder, region: SIMD4<Int32>,
                               width: Int, reflection: Bool) throws {
        try validate(region, width: width, reflection: reflection)
        viewport(encoder, width: width, height: Int(region.y), top: Int(region.x))
        if !reflection {
            let matrix = packet.contents().load(fromByteOffset: (offset + 8) * 4, as: simd_float4x4.self)
            projections.append(matrix)
        }
        let count = Int(body[offset+4])
        let header = offset
        offset += 24
        if body[3] & 1 == 0 {
            for _ in 0..<count { try draw(encoder) }
            return
        }
        var start = Int(body[header+5])
        for _ in 0..<count {
            if offset == start {
                offset = Int(body[header+6])
                start = 0
            } else { try draw(encoder) }
        }
        guard start == 0, offset == body[header+7] else { throw LandscapeFailure.command }
    }

    private mutating func draw(_ encoder: any MTL4RenderCommandEncoder) throws {
        guard offset + 6 <= body.count else { throw LandscapeFailure.command }
        let draw = try data.draw(Int(body[offset]))
        if draw.pipeline.volume { volume = true }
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
        if pipeline !== state {
            encoder.setRenderPipelineState(state)
            pipeline = state
        }
        if depth !== draw.pipeline.depth {
            encoder.setDepthStencilState(draw.pipeline.depth)
            depth = draw.pipeline.depth
        }
        if winding != flipped {
            encoder.setFrontFacing(flipped ? .clockwise : .counterClockwise)
            winding = flipped
        }
        if culling != cull {
            encoder.setCullMode(cull == 1 ? .back : cull == 2 ? .front : .none)
            culling = cull
        }
        for attribute in draw.attributes {
            let buffer = try data.buffer(attribute.buffer, flight: flight)
            table.setAddress(buffer.gpuAddress, index: attribute.slot)
        }
        for binding in draw.textures {
            let id = Int(body[offset])
            offset += 1
            if textures[binding] == id { continue }
            textures[binding] = Int32(truncatingIfNeeded: id)
            if id == 0 {
                guard let planar else { throw LandscapeFailure.missingImage }
                table.setTexture(planar.color.gpuResourceID, index: binding)
                table.setSamplerState(mirrorSampler.gpuResourceID, index: binding)
            } else {
                let image = try data.image(id, flight: flight)
                table.setTexture(image.texture.gpuResourceID, index: binding)
                table.setSamplerState(image.sampler.gpuResourceID, index: binding)
            }
        }
        offset = (offset + 3) & ~3
        guard offset + draw.uniforms <= body.count else { throw LandscapeFailure.command }
        if draw.uniforms > 0 { table.setAddress(packet.gpuAddress + UInt64(offset * 4), index: 0) }
        offset += draw.uniforms
        if draw.index > 0 {
            let indices = try data.buffer(draw.index, flight: flight)
            let stride = draw.indexBytes
            let skip = first * stride
            guard (first + count) * stride <= indices.length else { throw LandscapeFailure.vertexLayout }
            encoder.drawIndexedPrimitives(primitiveType: draw.primitive, indexCount: count,
                indexType: stride == 2 ? .uint16 : .uint32, indexBuffer: indices.gpuAddress + UInt64(skip),
                indexBufferLength: count * stride,
                instanceCount: instances)
        } else {
            encoder.drawPrimitives(primitiveType: draw.primitive, vertexStart: first, vertexCount: count, instanceCount: instances)
        }
        draws += 1
        if draw.primitive == .triangle { triangles += count / 3 * instances }
    }
}
