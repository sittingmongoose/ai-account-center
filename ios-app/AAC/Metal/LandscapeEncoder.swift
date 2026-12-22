import Metal
import simd

struct LandscapeTableShadow {
    private var addresses = SIMD32<UInt64>()
    private var knownAddresses: UInt32 = 0
    private var images = SIMD16<UInt32>()
    private var knownImages: UInt16 = 0
    private var textures = SIMD16<UInt>()
    private var knownTextures: UInt16 = 0
    private var samplers = SIMD16<UInt>()
    private var knownSamplers: UInt16 = 0

    mutating func replacesAddress(_ address: UInt64, at index: Int) -> Bool {
        let bit: UInt32 = 1 << index
        guard knownAddresses & bit == 0 || addresses[index] != address else { return false }
        addresses[index] = address
        knownAddresses |= bit
        return true
    }

    func holdsImage(_ id: UInt32, at index: Int) -> Bool {
        (knownImages & (1 << index)) != 0 && images[index] == id
    }

    mutating func replaces(_ binding: LandscapeTextureBinding, image id: UInt32,
                           at index: Int) -> (texture: Bool, sampler: Bool) {
        images[index] = id
        knownImages |= 1 << index
        let texture = Self.replaces(UInt(bitPattern: binding.textureIdentity), at: index,
                                    in: &textures, known: &knownTextures)
        let sampler = Self.replaces(UInt(bitPattern: binding.samplerIdentity), at: index,
                                    in: &samplers, known: &knownSamplers)
        return (texture, sampler)
    }

    private static func replaces(_ value: UInt, at index: Int, in values: inout SIMD16<UInt>,
                                 known: inout UInt16) -> Bool {
        let bit: UInt16 = 1 << index
        guard known & bit == 0 || values[index] != value else { return false }
        values[index] = value
        known |= bit
        return true
    }
}

struct LandscapeEncoder {
    private let flight: MetalFlight
    private let table: any MTL4ArgumentTable
    private let slot: LandscapeSlot
    private let data: LandscapeData
    private let packet: any MTLBuffer
    private let packetAddress: UInt64
    private let packetBytes: UnsafeRawPointer
    private let mirrorSampler: any MTLSamplerState
    private let body: UnsafeBufferPointer<UInt32>
    private var planar: LandscapeTextureBinding?
    private var offset = 4
    private let passFences = LandscapeK5.launch.passFences
    private var nativeResolve = false
    private(set) var dependencies: LandscapeFences?
    private var antialias = false
    #if LANDSCAPE_LAB
    private static let resolveReflection = ProcessInfo.processInfo.environment["LANDSCAPE_MIRROR_AA"] != "0"
    var comparing = false
    var outer = false
    private var control = false
    var costProbe = false
    var hidden = [String]()
    var collected = Set<String>()
    private var measure = false
    private var hide = ""
    private var fraction = 1
    private var singlePixel = false
    #endif
    private(set) var draws = 0
    private(set) var triangles = 0
    private(set) var bend: simd_float4x4?
    private(set) var volume = false
    private(set) var projections: [simd_float4x4] = []
    private(set) var paneShadowMap: (any MTLTexture)?

    init(flight: MetalFlight, slot: LandscapeSlot, packet: any MTLBuffer, count: Int,
         data: LandscapeData, mirrorSampler: any MTLSamplerState) throws {
        self.slot = slot
        self.flight = flight
        self.table = slot.table
        self.packet = packet
        self.data = data
        self.mirrorSampler = mirrorSampler
        packetAddress = packet.gpuAddress
        packetBytes = UnsafeRawPointer(packet.contents())
        body = UnsafeBufferPointer(start: packetBytes.assumingMemoryBound(to: UInt32.self), count: count)
        guard count >= 4, body[1] == count, (1...4).contains(body[0]) else { throw LandscapeFailure.command }
    }

    private var pipeline: ObjectIdentifier?
    private var depth: ObjectIdentifier?
    private var winding: Bool?
    private var culling: UInt32?
    private var bound = LandscapeTableShadow()

    private mutating func bindBuffer(_ address: UInt64, index: Int) {
        if bound.replacesAddress(address, at: index) { table.setAddress(address, index: index) }
    }

    private mutating func bindTexture(_ source: LandscapeTextureBinding, image id: UInt32, index: Int) {
        let replaced = bound.replaces(source, image: id, at: index)
        if replaced.texture { table.setTexture(source.texture, index: index) }
        if replaced.sampler { table.setSamplerState(source.sampler, index: index) }
    }

    private mutating func begin(_ surface: some LandscapeTarget, label: String, antialias: Bool = false, preserveDepth: Bool = false) throws -> any MTL4RenderCommandEncoder {
        self.antialias = antialias && surface.multisample != nil
        let pass = try surface.pass(antialias: self.antialias, preserveDepth: preserveDepth)
        guard let encoder = flight.commandBuffer.makeRenderCommandEncoder(descriptor: pass) else {
            throw LandscapeFailure.command
        }
        pipeline = nil
        depth = nil
        winding = nil
        culling = nil
        bound = LandscapeTableShadow()
        encoder.label = label
        var waits: MTLStages = nativeResolve ? [] : .fragment
        if !passFences || flight.awaitsTransfers { waits.insert(.blit) }
        if !waits.isEmpty {
            encoder.barrier(afterQueueStages: waits, beforeStages: [.vertex, .fragment], visibilityOptions: .device)
        }
        encoder.setArgumentTable(table, stages: [.vertex, .fragment])
        return encoder
    }

    mutating func encode(_ input: LandscapeFrame, preserveDepth: Bool,
                         timestamps: (any MTL4CounterHeap)?) throws -> LandscapeSurface {
        nativeResolve = input.resolve == .native
        dependencies = nativeResolve && passFences ? slot.fences : nil
        let target = try slot.target(flight, width: input.width, height: input.height, pass: .scene, preserveDepth: preserveDepth)
        try data.attach(to: flight)
        flight.residency.addAllocation(packet)
        let auxiliary = Int(body[0]) - input.regions.count
        let stormPass = body[3] & 1 != 0
        guard body[3] <= 3, (0...2).contains(auxiliary) else { throw LandscapeFailure.command }
        if body[3] & 2 != 0 {
            guard input.regions.count == 2, body.count >= 20 else { throw LandscapeFailure.command }
            let curve = packetBytes.load(fromByteOffset: 16, as: simd_float4x4.self)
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
        let includesLight = auxiliary > 0 && offset < body.count && body[offset] == 2
        let includesMirror = auxiliary == (includesLight ? 2 : 1)
        guard auxiliary == (includesLight ? 1 : 0) + (includesMirror ? 1 : 0), !(includesMirror && stormPass) else {
            throw LandscapeFailure.command
        }
        if includesLight {
            guard body.count >= offset + 24, (1...2048).contains(body[offset+1]), body[offset+2] == body[offset+1],
                  body[offset+3] == 0 else { throw LandscapeFailure.command }
            let side = Int(body[offset+1])
            let map = try slot.shadowTarget(flight, size: side)
            let light = try begin(map, label: "Pane shadow map", preserveDepth: true)
            defer { light.endEncoding() }
            try pass(light, region: SIMD4(0, Int32(side), 0, 0), width: side, kind: 2)
            endAuxiliary(light)
            paneShadowMap = map.depth
        } else {
            slot.discardShadow()
        }
        if includesMirror {
            guard body.count >= offset + 24, body[offset] == 1, [384, 640].contains(body[offset+1]),
                  body[offset+2] * 8 == body[offset+1] * 5 else { throw LandscapeFailure.command }
            let image = try slot.target(flight, width: Int(body[offset+1]), height: Int(body[offset+2]), pass: .reflection)
            #if LANDSCAPE_LAB
            let reflection = try begin(image, label: "Water reflections", antialias: input.antialias && Self.resolveReflection)
            #else
            let reflection = try begin(image, label: "Water reflections", antialias: input.antialias)
            #endif
            defer { reflection.endEncoding() }
            if let dependencies, includesLight {
                reflection.waitForFence(dependencies.auxiliary, beforeEncoderStages: .fragment)
            }
            try pass(reflection, region: SIMD4(0, Int32(image.height), 0, 0), width: image.width, kind: 1)
            endAuxiliary(reflection)
            planar = LandscapeTextureBinding(texture: image.color, sampler: mirrorSampler)
        } else if stormPass {
            try storm(input)
        } else {
            slot.discardAuxiliary()
        }
        if let timestamps { flight.commandBuffer.writeTimestamp(counterHeap: timestamps, index: 1) }
        #if LANDSCAPE_LAB
        if costProbe, let timestamps {
            let savedOffset = offset
            let savedDraws = draws
            let savedTriangles = triangles
            let samples = antialias
            for trial in 0..<3 {
                if comparing {
                    control = trial == 0 ? outer : !outer
                } else if hidden.isEmpty {
                    singlePixel = trial == 0
                    fraction = trial == 1 ? 2 : 1
                    antialias = samples && trial != 2
                } else {
                    hide = hidden[trial]
                }
                let trialEncoder = try begin(target, label: "Measure scene", preserveDepth: preserveDepth)
                do {
                    defer { trialEncoder.endEncoding() }
                    if let dependencies, includesLight || includesMirror || stormPass {
                        trialEncoder.waitForFence(dependencies.auxiliary, beforeEncoderStages: .fragment)
                    }
                    for region in input.regions {
                        try pass(trialEncoder, region: region, width: input.width, kind: 0)
                    }
                    trialEncoder.barrier(afterStages: .fragment, beforeQueueStages: .fragment, visibilityOptions: .device)
                }
                flight.commandBuffer.writeTimestamp(counterHeap: timestamps, index: 5+trial)
                projections.removeAll(keepingCapacity: true)
                offset = savedOffset
                draws = savedDraws
                triangles = savedTriangles
            }
            antialias = samples
        }
        control = comparing && outer
        measure = costProbe
        hide = ""
        #endif
        let encoder = try begin(target, label: "Calibrated landscape", antialias: input.antialias, preserveDepth: preserveDepth)
        defer { encoder.endEncoding() }
        if let dependencies, includesLight || includesMirror || stormPass {
            encoder.waitForFence(dependencies.auxiliary, beforeEncoderStages: .fragment)
        }
        for region in input.regions {
            try pass(encoder, region: region, width: input.width, kind: 0)
        }
        guard offset == body.count else { throw LandscapeFailure.command }
        if let dependencies {
            encoder.updateFence(dependencies.main, afterEncoderStages: .fragment)
        } else {
            encoder.barrier(afterStages: .fragment, beforeQueueStages: nativeResolve ? [.fragment, .dispatch] : .all,
                            visibilityOptions: .device)
        }
        return target
    }

    private mutating func storm(_ input: LandscapeFrame) throws {
        let panes = offset
        let width = (input.width + 1) / 2
        let height = (input.height + 1) / 2 + 1
        let image = try slot.target(flight, width: width, height: height, pass: .storm)
        let encoder = try begin(image, label: "Storm radiance")
        defer { encoder.endEncoding() }
        for region in input.regions {
            try validate(region, width: input.width, kind: 0)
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
        offset = panes
        endAuxiliary(encoder)
        planar = LandscapeTextureBinding(texture: image.color, sampler: mirrorSampler)
    }

    private func endAuxiliary(_ encoder: any MTL4RenderCommandEncoder) {
        if let dependencies {
            encoder.updateFence(dependencies.auxiliary, afterEncoderStages: .fragment)
        } else {
            encoder.barrier(afterStages: .fragment, beforeQueueStages: .fragment, visibilityOptions: .device)
        }
    }

    private func validate(_ region: SIMD4<Int32>, width: Int, kind: UInt32) throws {
        guard offset + 24 <= body.count, body[offset] == kind, body[offset+1] == width,
              body[offset+2] == region.y, body[offset+3] == region.x else { throw LandscapeFailure.invalidFrame }
    }

    private func viewport(_ encoder: any MTL4RenderCommandEncoder, width: Int, height: Int, top: Int) {
        #if LANDSCAPE_LAB
        let width = max(1, width / fraction)
        let height = max(1, height / fraction)
        #endif
        encoder.setViewport(MTLViewport(originX: 0, originY: Double(top), width: Double(width),
                                        height: Double(height), znear: 0, zfar: 1))
        #if LANDSCAPE_LAB
        encoder.setScissorRect(MTLScissorRect(x: 0, y: top, width: singlePixel ? 1 : width, height: singlePixel ? 1 : height))
        #else
        encoder.setScissorRect(MTLScissorRect(x: 0, y: top, width: width, height: height))
        #endif
    }

    private mutating func pass(_ encoder: any MTL4RenderCommandEncoder, region: SIMD4<Int32>,
                               width: Int, kind: UInt32) throws {
        try validate(region, width: width, kind: kind)
        viewport(encoder, width: width, height: Int(region.y), top: Int(region.x))
        if kind == 0 {
            let matrix = packetBytes.load(fromByteOffset: (offset + 8) * 4, as: simd_float4x4.self)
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
        #if LANDSCAPE_LAB
        if measure { collected.insert(draw.shaderName) }
        if !hide.isEmpty, draw.shaderName == hide {
            offset = ((offset + 6 + draw.textures.count + 3) & ~3) + draw.uniforms
            return
        }
        #endif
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
        let stateIdentity = ObjectIdentifier(state)
        if pipeline != stateIdentity {
            encoder.setRenderPipelineState(state)
            pipeline = stateIdentity
        }
        let depthIdentity = ObjectIdentifier(draw.pipeline.depth)
        if depth != depthIdentity {
            encoder.setDepthStencilState(draw.pipeline.depth)
            depth = depthIdentity
        }
        if winding != flipped {
            encoder.setFrontFacing(flipped ? .clockwise : .counterClockwise)
            winding = flipped
        }
        if culling != cull {
            encoder.setCullMode(cull == 1 ? .back : cull == 2 ? .front : .none)
            culling = cull
        }
        let inputs = try data.inputs(of: draw)
        for attribute in inputs.attributes {
            let version = try attribute.stream.version(in: flight)
            bindBuffer(version.address, index: attribute.slot)
        }
        for binding in draw.textures {
            let id = body[offset]
            offset += 1
            if bound.holdsImage(id, at: binding) { continue }
            let source: LandscapeTextureBinding
            if id == 0 {
                guard let planar else { throw LandscapeFailure.missingImage }
                source = planar
            } else {
                source = try data.image(Int(id), flight: flight).binding
            }
            bindTexture(source, image: id, index: binding)
        }
        offset = (offset + 3) & ~3
        guard offset + draw.uniforms <= body.count else { throw LandscapeFailure.command }
        if draw.uniforms > 0 { bindBuffer(packetAddress + UInt64(offset * 4), index: 0) }
        offset += draw.uniforms
        if draw.index > 0 {
            guard let stream = inputs.index else { throw LandscapeFailure.vertexData }
            let indices = try stream.version(in: flight)
            let stride = draw.indexBytes
            let skip = first * stride
            guard (first + count) * stride <= indices.length else { throw LandscapeFailure.vertexLayout }
            encoder.drawIndexedPrimitives(primitiveType: draw.primitive, indexCount: count,
                indexType: draw.indexType, indexBuffer: indices.address + UInt64(skip),
                indexBufferLength: count * stride,
                instanceCount: instances)
        } else {
            encoder.drawPrimitives(primitiveType: draw.primitive, vertexStart: first, vertexCount: count, instanceCount: instances)
        }
        draws += 1
        if draw.primitive == .triangle { triangles += count / 3 * instances }
    }
}
