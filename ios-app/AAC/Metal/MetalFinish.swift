import Metal
import simd
import Synchronization

final class MetalFinish {
    private enum Failure: Error {
        case invalidFrame, allocation, encoding
    }

    final class Meter {
        let width, height, step, columns, rows: Int
        let full: Bool
        let curve, output: any MTLBuffer

        init(device: any MTLDevice, width: Int, height: Int, step: Int, full: Bool) throws {
            guard [4, 8, 16, 32].contains(step), (step...8192).contains(width),
                  (2 * step...8192).contains(height), height.isMultiple(of: 2) else { throw Failure.invalidFrame }
            self.width = width
            self.height = height
            self.step = step
            self.full = full
            columns = (width + step / 2 - 1) / step
            rows = (height / 2 + step / 2 - 1) / step
            let count = 2 * columns * rows
            guard let curve = device.makeBuffer(length: 16 + 48 * count, options: .storageModeShared),
                  let output = device.makeBuffer(length: 8 * (full ? width * height : count), options: .storageModeShared)
            else { throw Failure.allocation }
            self.curve = curve
            self.output = output
            let grid = SIMD4<Float>(Float(step), Float(columns), Float(rows), full ? 1 : 0)
            curve.contents().storeBytes(of: grid, as: SIMD4<Float>.self)
        }

        func bind(_ table: any MTL4ArgumentTable, _ residency: any MTLResidencySet) {
            residency.addAllocation(curve)
            residency.addAllocation(output)
            table.setAddress(curve.gpuAddress, index: 1)
            table.setAddress(output.gpuAddress, index: 2)
        }
    }

    static func halfLimit(_ limit: Float) -> Float {
        let headroom = limit.isFinite ? min(max(limit, 1), Float(Float16.greatestFiniteMagnitude)) : 1
        let rounded = Float16(headroom)
        return Float(Float(rounded) > headroom ? rounded.nextDown : rounded)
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

    struct Parameters {
        let background: SIMD4<Float>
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
        let rows: SIMD2<Float>
        let across: SIMD2<Float>
        let seamSide: Float
        let pastRows: SIMD2<Float>
        let levels: SIMD2<Float>
    }

    private struct Film {
        let plain, seam: any MTLRenderPipelineState
        let look: Look
    }

    private struct Look: Hashable {
        var folded = false, measured = false, fixed = false, direct = false, restored = false, cavity = true
        var shadowed = false, dressed = false
    }

    struct PaneShade {
        let receiver: simd_float4x4
        let depths: SIMD4<Float>
        let contact: SIMD4<Float>
    }

    struct PaneShadow {
        let map: any MTLTexture
        let panes: [PaneShade]
    }

    struct Costume {
        let frame: simd_float4x4
        let facing: simd_float3x3
        let eye, look, place, lens: SIMD4<Float>
    }

    static let paneShadeWords = 24
    static let costumeWords = 44

    private static func columns(_ words: UnsafeBufferPointer<Float>, each length: Int) throws -> [[SIMD4<Float>]] {
        guard (1...2).contains(words.count / length), words.count.isMultiple(of: length),
              words.allSatisfy({ $0.isFinite }) else { throw Failure.invalidFrame }
        return stride(from: 0, to: words.count, by: length).map { pane in
            stride(from: pane, to: pane + length, by: 4).map { SIMD4(words[$0], words[$0 + 1], words[$0 + 2], words[$0 + 3]) }
        }
    }

    static func paneShades(_ words: UnsafeBufferPointer<Float>) throws -> [PaneShade] {
        let panes = try columns(words, each: paneShadeWords)
        guard panes.count == 2 else { throw Failure.invalidFrame }
        return panes.map {
            PaneShade(receiver: simd_float4x4($0[0], $0[1], $0[2], $0[3]), depths: $0[4], contact: $0[5])
        }
    }

    static func costumes(_ words: UnsafeBufferPointer<Float>) throws -> [Costume] {
        let panes = try columns(words, each: costumeWords)
        guard panes.allSatisfy({ (1...2).contains($0[10].x) }) else { throw Failure.invalidFrame }
        return panes.map {
            Costume(frame: simd_float4x4($0[0], $0[1], $0[2], $0[3]),
                    facing: simd_float3x3(columns: (simd_make_float3($0[4]), simd_make_float3($0[5]), simd_make_float3($0[6]))),
                    eye: $0[7], look: $0[8], place: $0[9], lens: $0[10])
        }
    }

    private final class PaneShading {
        let pipeline: any MTLComputePipelineState
        let tables: [any MTL4ArgumentTable]
        let constants: [any MTLBuffer]

        init(_ compiler: any MTL4Compiler, _ library: any MTLLibrary, slots: Int) throws {
            let descriptor = MTL4ComputePipelineDescriptor()
            descriptor.computeFunctionDescriptor = MetalFinish.function(library, "finishPaneShadows")
            pipeline = try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
            let table = MTL4ArgumentTableDescriptor()
            table.maxBufferBindCount = 2
            table.maxTextureBindCount = 3
            table.initializeBindings = true
            tables = try (0..<slots).map { _ in try library.device.makeArgumentTable(descriptor: table) }
            constants = try (0..<slots).map { _ in
                guard let buffer = library.device.makeBuffer(length: 512, options: .storageModeShared) else {
                    throw Failure.allocation
                }
                return buffer
            }
        }
    }

    private final class Frame {
        let table: any MTL4ArgumentTable
        let constants: any MTLBuffer
        var light = [[any MTLTexture]](repeating: [], count: 2)
        var haze = [[any MTLTexture]](repeating: [], count: 2)
        var worn = [any MTLTexture](), carved = [any MTLTexture]()
        var shared = [false, false]

        init(_ device: any MTLDevice) throws {
            let descriptor = MTL4ArgumentTableDescriptor()
            descriptor.maxBufferBindCount = 4
            descriptor.maxTextureBindCount = 11
            descriptor.initializeBindings = true
            table = try device.makeArgumentTable(descriptor: descriptor)
            guard let buffer = device.makeBuffer(length: 1024, options: .storageModeShared) else {
                throw Failure.allocation
            }
            constants = buffer
        }

        func bind(_ panel: Int) {
            table.setAddress(address(panel), index: 0)
        }

        func address(_ panel: Int) -> UInt64 {
            constants.gpuAddress + UInt64(panel * 256)
        }

        func wear(_ costume: Costume, _ panel: Int) {
            let place = 512 + panel * 256
            constants.contents().storeBytes(of: costume, toByteOffset: place, as: Costume.self)
            table.setAddress(constants.gpuAddress + UInt64(place), index: 3)
        }

        func fit(_ images: [any MTLTexture], panes: [SIMD2<Int>], residency: any MTLResidencySet) throws {
            worn = try fitted(worn, images.map { SIMD2($0.width, $0.height) }, .rgb9e5Float)
            carved = try fitted(carved, panes.map { ($0 &+ 3) / 4 }, .rgba16Float)
            for texture in worn + carved { residency.addAllocation(texture) }
        }

        private func fitted(_ kept: [any MTLTexture], _ sizes: [SIMD2<Int>], _ format: MTLPixelFormat) throws -> [any MTLTexture] {
            if kept.map({ SIMD2($0.width, $0.height) }) == sizes { return kept }
            return try sizes.map { try picture($0.x, $0.y, format) }
        }

        private func picture(_ width: Int, _ height: Int, _ format: MTLPixelFormat = .rgba16Float) throws -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: format, width: width, height: height, mipmapped: false
            )
            descriptor.usage = [.shaderRead, .shaderWrite]
            descriptor.storageMode = .private
            guard let texture = constants.device.makeTexture(descriptor: descriptor) else {
                throw Failure.allocation
            }
            return texture
        }

        func prepare(_ panel: Int, width: Int, height: Int, residency: any MTLResidencySet, focus: Bool = false) throws {
            let buffers = focus ? haze[panel] : light[panel]
            let reuse = !focus || !shared[panel]
            if focus { shared[panel] = false }
            if reuse && buffers.first?.width == width && buffers.first?.height == height {
                for texture in buffers { residency.addAllocation(texture) }
                return
            }
            let allocated = try (focus ? [1, 1] : [1, 2, 6, 2]).map { divisor in
                try picture((width + divisor - 1) / divisor, (height + divisor - 1) / divisor)
            }
            if focus { haze[panel] = allocated } else { light[panel] = allocated }
            for texture in allocated { residency.addAllocation(texture) }
        }
    }

    private let frames: [Frame]
    private let compiler: any MTL4Compiler
    private let library: any MTLLibrary
    private var paneShading: PaneShading?
    private let films: Films
    private var foreseen: Set<Look> = [], unprepared: [Look] = []
    private var shadedMeasuredFilm: (any MTLRenderPipelineState)?
    private let gather, colorGather: any MTLComputePipelineState
    private let spread, bloom, bloomJoined: any MTLComputePipelineState
    private let restore, restoreCavity: Film
    var backdrop = SIMD3<Float>.zero
    private let aperture: any MTLComputePipelineState
    private let film, foldedGlow, foldedRestore, foldedRestoreCavity, foldedDirect: Film
    private let measuredFilm: (any MTLRenderPipelineState)?
    private let spreadJoined: any MTLComputePipelineState
    private(set) var joinedUsed = false

    private static func function(_ library: any MTLLibrary, _ name: String) -> MTL4LibraryFunctionDescriptor {
        let descriptor = MTL4LibraryFunctionDescriptor()
        descriptor.library = library
        descriptor.name = name
        return descriptor
    }

    private static func filmPipeline(
        _ compiler: any MTL4Compiler, _ library: any MTLLibrary, _ look: Look, band: Bool = false
    ) throws -> any MTLRenderPipelineState {
        var useGlow = look.folded
        var readback = look.measured
        var useFixed = look.fixed
        var useHaze = !look.folded
        var useDirect = look.direct
        var useSource = !look.fixed && !look.direct && !look.restored
        var useRestored = look.restored || look.fixed
        var useCavity = look.cavity
        var useLook = look.dressed
        let constants = MTLFunctionConstantValues()
        constants.setConstantValue(&useGlow, type: .bool, index: 0)
        constants.setConstantValue(&readback, type: .bool, index: 1)
        constants.setConstantValue(&useFixed, type: .bool, index: 2)
        constants.setConstantValue(&useHaze, type: .bool, index: 4)
        constants.setConstantValue(&useDirect, type: .bool, index: 5)
        constants.setConstantValue(&useSource, type: .bool, index: 6)
        constants.setConstantValue(&useRestored, type: .bool, index: 7)
        constants.setConstantValue(&useCavity, type: .bool, index: 8)
        constants.setConstantValue(&useLook, type: .bool, index: 10)
        if look.shadowed {
            var shades = true
            constants.setConstantValue(&shades, type: .bool, index: 9)
        }
        let specialized = MTL4SpecializedFunctionDescriptor()
        specialized.functionDescriptor = function(library, band ? "finishFilmSeam" : "finishFilm")
        specialized.constantValues = constants
        let descriptor = MTL4RenderPipelineDescriptor()
        descriptor.colorAttachments[0].pixelFormat = .rgba16Float
        descriptor.vertexFunctionDescriptor = function(library, band ? "finishTriangleBand" : "finishTriangle")
        descriptor.fragmentFunctionDescriptor = specialized
        return try compiler.makeRenderPipelineState(descriptor: descriptor, compilerTaskOptions: nil)
    }

    private static func filmVariant(
        _ compiler: any MTL4Compiler, _ library: any MTLLibrary, _ look: Look
    ) throws -> Film {
        Film(plain: try filmPipeline(compiler, library, look),
             seam: try filmPipeline(compiler, library, look, band: true), look: look)
    }

    private enum Tailor: String, CaseIterable {
        case picture = "finishDress", light = "finishDressLight", relief = "finishRelief"
    }

    private final class Films: Sendable {
        private let compiler: any MTL4Compiler
        private let library: any MTLLibrary
        private let made = Mutex<[Look: Film]>([:])
        private let tailored = Mutex<[Tailor: any MTLComputePipelineState]>([:])

        init(_ compiler: any MTL4Compiler, _ library: any MTLLibrary) {
            self.compiler = compiler
            self.library = library
        }

        func film(_ look: Look) throws -> Film {
            if let ready = made.withLock({ $0[look] }) { return ready }
            let film = try MetalFinish.filmVariant(compiler, library, look)
            made.withLock { $0[look] = film }
            return film
        }

        func dresser(_ tailor: Tailor) throws -> any MTLComputePipelineState {
            if let ready = tailored.withLock({ $0[tailor] }) { return ready }
            let descriptor = MTL4ComputePipelineDescriptor()
            descriptor.computeFunctionDescriptor = MetalFinish.function(library, tailor.rawValue)
            let dresser = try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
            tailored.withLock { $0[tailor] = dresser }
            return dresser
        }
    }

    private func variant(of base: Film, shadowed: Bool, dressed: Bool) throws -> Film {
        var look = base.look
        look.shadowed = shadowed
        look.dressed = true
        if foreseen.insert(look).inserted { unprepared.append(look) }
        look.dressed = dressed
        return shadowed || dressed ? try films.film(look) : base
    }

    func takeUnprepared() -> [@Sendable () throws -> Void] {
        guard !unprepared.isEmpty else { return [] }
        defer { unprepared = [] }
        let tailors: [@Sendable () throws -> Void] = Tailor.allCases.map { [films] tailor in { _ = try films.dresser(tailor) } }
        return tailors + unprepared.map { [films] look in { _ = try films.film(look) } }
    }

    private func carve(_ encoder: any MTL4ComputeCommandEncoder, frame: Frame, depth: any MTLTexture, costumes: [Costume]) throws {
        encoder.setComputePipelineState(try films.dresser(.relief))
        frame.table.setTexture(depth.gpuResourceID, index: 1)
        for (index, costume) in costumes.enumerated() {
            let carved = frame.carved[index]
            frame.bind(index)
            frame.wear(costume, index)
            frame.table.setTexture(carved.gpuResourceID, index: 2)
            encoder.dispatchThreads(threadsPerGrid: MTLSize(width: carved.width, height: carved.height, depth: 1),
                                    threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
        }
    }

    private func dressLight(_ encoder: any MTL4ComputeCommandEncoder, frame: Frame, costumes: [Costume]) throws {
        encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
        encoder.setComputePipelineState(try films.dresser(.light))
        for (index, costume) in costumes.enumerated() {
            let fine = frame.light[index][0]
            frame.wear(costume, index)
            frame.table.setTexture(fine.gpuResourceID, index: 2)
            encoder.dispatchThreads(threadsPerGrid: MTLSize(width: fine.width, height: fine.height, depth: 1),
                                    threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
        }
    }

    private func dress(_ encoder: any MTL4ComputeCommandEncoder, frame: Frame, source: any MTLTexture, enhanced: [any MTLTexture]?,
                       depth: any MTLTexture, regions: [SIMD4<Int32>], costumes: [Costume], pyramid: Bool) throws {
        encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
        encoder.setComputePipelineState(try films.dresser(.picture))
        frame.table.setTexture(depth.gpuResourceID, index: 1)
        frame.table.setTexture(source.gpuResourceID, index: 3)
        for (index, region) in regions.enumerated() {
            let image = enhanced?[index] ?? source
            frame.bind(index)
            frame.wear(costumes[index], index)
            frame.table.setTexture(image.gpuResourceID, index: 0)
            frame.table.setTexture(frame.worn[enhanced == nil ? 0 : index].gpuResourceID, index: 2)
            for (slot, level) in [0, 3].enumerated() {
                frame.table.setTexture((pyramid ? frame.light[index][level] : source).gpuResourceID, index: slot + 4)
            }
            frame.table.setTexture(frame.carved[index].gpuResourceID, index: 6)
            encoder.dispatchThreads(threadsPerGrid: MTLSize(width: image.width, height: enhanced == nil ? Int(region.y) : image.height, depth: 1),
                                    threadsPerThreadgroup: MTLSize(width: 32, height: 16, depth: 1))
        }
    }

    private func shadedMeasured() throws -> any MTLRenderPipelineState {
        if let shadedMeasuredFilm { return shadedMeasuredFilm }
        let state = try Self.filmPipeline(compiler, library, Look(measured: true, shadowed: true))
        shadedMeasuredFilm = state
        return state
    }

    private func paneShader() throws -> PaneShading {
        if let paneShading { return paneShading }
        let made = try PaneShading(compiler, library, slots: frames.count)
        paneShading = made
        return made
    }

    private func shade(_ encoder: any MTL4ComputeCommandEncoder, frame: Frame, slot: Int, depth: any MTLTexture,
                       paneShadow: PaneShadow, residency: any MTLResidencySet) throws {
        let shading = try paneShader()
        let table = shading.tables[slot], constants = shading.constants[slot]
        residency.addAllocation(constants)
        residency.addAllocation(paneShadow.map)
        encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
        encoder.setComputePipelineState(shading.pipeline)
        encoder.setArgumentTable(table)
        table.setTexture(depth.gpuResourceID, index: 0)
        table.setTexture(paneShadow.map.gpuResourceID, index: 2)
        for (index, pane) in paneShadow.panes.enumerated() {
            let fine = frame.light[index][0]
            constants.contents().storeBytes(of: pane, toByteOffset: index * 256, as: PaneShade.self)
            table.setAddress(constants.gpuAddress + UInt64(index * 256), index: 0)
            table.setAddress(frame.address(index), index: 1)
            table.setTexture(fine.gpuResourceID, index: 1)
            encoder.dispatchThreads(threadsPerGrid: MTLSize(width: fine.width, height: fine.height, depth: 1),
                                    threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
        }
        encoder.setArgumentTable(frame.table)
    }

    init(device: any MTLDevice, library: any MTLLibrary, metering: Bool = false) throws {
        let compiler = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
        self.compiler = compiler
        self.library = library
        films = Films(compiler, library)
        func function(_ name: String) -> MTL4LibraryFunctionDescriptor {
            Self.function(library, name)
        }
        func compute(_ name: String) throws -> any MTLComputePipelineState {
            let descriptor = MTL4ComputePipelineDescriptor()
            descriptor.computeFunctionDescriptor = function(name)
            return try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        }
        func gatherPipeline(_ bindDepth: Bool) throws -> any MTLComputePipelineState {
            var depth = bindDepth
            let constants = MTLFunctionConstantValues()
            constants.setConstantValue(&depth, type: .bool, index: 3)
            let specialized = MTL4SpecializedFunctionDescriptor()
            specialized.functionDescriptor = function("finishGather")
            specialized.constantValues = constants
            let descriptor = MTL4ComputePipelineDescriptor()
            descriptor.computeFunctionDescriptor = specialized
            return try compiler.makeComputePipelineState(descriptor: descriptor, compilerTaskOptions: nil)
        }
        gather = try gatherPipeline(true)
        colorGather = try gatherPipeline(false)
        spread = try compute("finishSpread")
        spreadJoined = try compute("finishSpreadJoined")
        bloom = try compute("finishBloom")
        bloomJoined = try compute("finishBloomJoined")
        aperture = try compute("finishDefocus")
        film = try Self.filmVariant(compiler, library, Look())
        foldedGlow = try Self.filmVariant(compiler, library, Look(folded: true))
        foldedRestore = try Self.filmVariant(compiler, library, Look(folded: true, restored: true, cavity: false))
        foldedRestoreCavity = try Self.filmVariant(compiler, library, Look(folded: true, restored: true))
        foldedDirect = try Self.filmVariant(compiler, library, Look(folded: true, direct: true))
        restore = try Self.filmVariant(compiler, library, Look(folded: true, fixed: true, cavity: false))
        restoreCavity = try Self.filmVariant(compiler, library, Look(folded: true, fixed: true))
        measuredFilm = metering ? try Self.filmPipeline(compiler, library, Look(measured: true)) : nil
        frames = try (0..<3).map { _ in try Frame(device) }
    }

    static func cavityPairs(effects: Bool, quality: Float, contact: UInt32? = nil) -> UInt32 {
        guard effects else { return 0 }
        if let contact { return min(contact, 3) }
        return quality >= 0.88 ? 3 : 0
    }

    static func needsDepth(effects: Bool, quality: Float, contact: UInt32? = nil) -> Bool {
        cavityPairs(effects: effects, quality: quality, contact: contact) > 0
    }

    static func across(_ bend: simd_float4x4?, width: Int) -> [SIMD2<Float>] {
        let identity = [SIMD2<Float>(1, 0), SIMD2<Float>(1, 0)]
        guard let bend else { return identity }
        func crease(_ pane: Int) -> SIMD2<Double>? {
            let shape = SIMD4<Double>(bend[pane * 2]), view = SIMD4<Double>(bend[pane * 2 + 1])
            let sag = shape.x * (1 - cos(shape.y / shape.x))
            guard shape.x > 0, sag.isFinite, view.x.isFinite, view.z.isFinite, view.z > sag else { return nil }
            return SIMD2(view.x, sag / view.z)
        }
        guard let first = crease(0), let second = crease(1) else { return identity }
        func across(_ own: SIMD2<Double>, _ other: SIMD2<Double>) -> SIMD2<Float> {
            let scale = 1 + abs(other.x) * other.y
            let ratio = (1 + abs(own.x) * own.y) / scale, offset = (own.x * own.y - other.x * other.y) / scale
            return SIMD2(Float(ratio), Float((0.5 + 0.5 * (offset - ratio)) * Double(width)))
        }
        return [across(first, second), across(second, first)]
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
        cinematic: Bool, effects: Bool, quality: Float, brightness: Float? = nil, contact: UInt32? = nil, jitter: SIMD2<Float> = .zero,
        bend: simd_float4x4? = nil, joined: Bool, volume: Bool = false,
        outgoing: Exposure? = nil, remaining: Float = 0, defocus: Float = 0,
        meter: Meter? = nil, paneShadow: PaneShadow? = nil, costumes: [Costume]? = nil
    ) throws {
        guard frames.indices.contains(slot), (1...2).contains(regions.count),
              !joined || regions.count == 2 && Int(regions[1].x) == Int(regions[0].x) + Int(regions[0].y) &&
                regions[0].z == regions[1].z && Int(regions[0].w) + Int(regions[1].w) == destination.height,
              enhanced == nil || enhanced?.count == regions.count,
              jitter.x.isFinite, jitter.y.isFinite,
              depth.width == source.width, depth.height == source.height,
              source.pixelFormat == .rgba16Float, depth.pixelFormat == .depth32Float,
              destination.pixelFormat == .rgba16Float,
              regions.reduce(0, { $0 + Int($1.w) }) <= destination.height else { throw Failure.invalidFrame }
        joinedUsed = joined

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
        let pairs = Self.cavityPairs(effects: effects, quality: quality, contact: contact)
        let cavity = pairs > 0
        let shaded = paneShadow != nil
        let pyramid = effects || shaded
        let contrast = cavity || shaded
        guard depth.storageMode != .memoryless || !contrast && costumes == nil,
              paneShadow.map({ $0.panes.count == regions.count && $0.map.pixelFormat == .depth32Float }) ?? true,
              costumes.map({ $0.count == regions.count && meter == nil }) ?? true
        else { throw Failure.invalidFrame }
        let divisor = pairs == 3 ? 3 : 4
        let ceiling = Self.halfLimit(limit)
        if let meter {
            guard measuredFilm != nil, bend == nil, !joined, regions.count == 2, meter.width == destination.width,
                  meter.height == destination.height,
                  regions.allSatisfy({ Int($0.z) == meter.width && Int($0.w) == meter.height / 2 })
            else { throw Failure.invalidFrame }
            meter.bind(frame.table, residency)
        }
        residency.addAllocation(frame.constants)
        func rows(_ first: SIMD4<Int32>, _ last: SIMD4<Int32>) -> SIMD2<Float> {
            SIMD2(Float(first.x) + 0.5, Float(last.x) + (Float(last.y) - 0.5))
        }
        let maps = joined ? Self.across(bend, width: source.width) : [SIMD2<Float>(1, 0), SIMD2<Float>(1, 0)]
        let pastJoined = joined && outgoing.map {
            $0.regions.count == 2 && Int($0.regions[1].x) == Int($0.regions[0].x) + Int($0.regions[0].y)
        } == true
        for (index, region) in regions.enumerated() {
            let width = Int(region.z), height = Int(region.w)
            guard region.x >= 0, region.y > 0, Int(region.x) + Int(region.y) <= source.height,
                  width > 0, width <= destination.width, height > 0 else { throw Failure.invalidFrame }
            if let image = enhanced?[index],
               image.width != width || image.height != height || image.pixelFormat != .rgba16Float
                || costumes != nil && (width < source.width || height < Int(region.y)) {
                throw Failure.invalidFrame
            }
            let top = index == 0 ? 0 : destination.height - height
            let old = outgoing?.regions[index]
            let pastRows = outgoing.map { prior in
                (pastJoined ? rows(prior.regions[0], prior.regions[1]) : rows(prior.regions[index], prior.regions[index]))
                    - Float(prior.regions[index].x)
            } ?? .zero
            if focus {
                let fieldWidth = min((width + 1) / 2, 150)
                let fieldHeight = max(1, min(256, (height * fieldWidth + width / 2) / width))
                try frame.prepare(index, width: fieldWidth, height: fieldHeight, residency: residency, focus: true)
            }
            if pyramid {
                try frame.prepare(index, width: (source.width + divisor - 1) / divisor,
                                  height: (Int(region.y) + divisor - 1) / divisor, residency: residency)
            }
            let levels = SIMD2<Float>(pyramid ? Float(frame.light[index][3].height) : 0,
                                      focus ? Float(frame.haze[index][1].height) : 0)
            let params = Parameters(
                background: SIMD4(backdrop, 1),
                inputSize: SIMD2(Float(source.width), Float(region.y)), inputY: Float(region.x), cavity: pairs,
                outputSize: SIMD2(Float(width), Float(height)), outputY: Float(top), enhanced: enhanced == nil ? 0 : 1,
                jitter: enhanced == nil ? .zero : jitter, ceiling: ceiling, cinematic: cinematic ? 1 : 0,
                intensity: effects ? (brightness ?? (cinematic ? 0.64 : 0.36)) * (cinematic ? 0.68 : 1) : 0,
                volume: volume || costumes != nil ? 1 : 0,
                bend: bend?[index * 2] ?? .zero, viewer: bend?[index * 2 + 1] ?? .zero,
                dissolve: SIMD4(outgoing == nil ? 0 : remaining, Float(old?.x ?? 0), Float(old?.y ?? 0), Float(destination.height)),
                defocus: defocus, captured: outgoing?.fields.isEmpty == false ? 1 : 0,
                rows: joined ? rows(regions[0], regions[1]) : rows(region, region), across: maps[index],
                seamSide: joined ? (index == 0 ? 1 : -1) : 0, pastRows: pastRows, levels: levels
            )
            frame.constants.contents().storeBytes(of: params, toByteOffset: index * 256, as: Parameters.self)
        }

        if costumes == nil { (frame.worn, frame.carved) = ([], []) } else {
            try frame.fit(enhanced ?? [source], panes: regions.map { SIMD2(source.width, Int($0.y)) }, residency: residency)
        }
        let shown = costumes == nil ? enhanced ?? [source] : frame.worn
        if pyramid || focus || costumes != nil {
            guard let encoder = commandBuffer.makeComputeCommandEncoder() else { throw Failure.encoding }
            if enhanced != nil || outgoing != nil {
                encoder.barrier(afterQueueStages: .all, beforeStages: .dispatch, visibilityOptions: .device)
            }
            encoder.setArgumentTable(frame.table)
            if let costumes { try carve(encoder, frame: frame, depth: depth, costumes: costumes) }
            if cavity {
                frame.table.setTexture(depth.gpuResourceID, index: 1)
                frame.table.setTexture(source.gpuResourceID, index: 3)
            }
            if focus && outgoing?.fields.isEmpty != false {
                frame.table.setTexture((outgoing?.image ?? source).gpuResourceID, index: 5)
            }
            for level in 0..<(pyramid ? 3 : 2) {
                if level > 0 {
                    encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
                }
                if focus && level < 2 {
                    encoder.setComputePipelineState(level == 0 ? aperture : joined ? spreadJoined : spread)
                    for index in regions.indices {
                        if level == 0 {
                            frame.bind(index)
                            if let outgoing, !outgoing.fields.isEmpty {
                                frame.table.setTexture(outgoing.fields[index].gpuResourceID, index: 5)
                            }
                        } else if joined {
                            frame.bind(index)
                            frame.table.setTexture(frame.haze[1 - index][0].gpuResourceID, index: 6)
                        }
                        let field = frame.haze[index]
                        let output = field[level]
                        frame.table.setTexture((level == 0 ? source : field[0]).gpuResourceID, index: 0)
                        frame.table.setTexture(output.gpuResourceID, index: 2)
                        encoder.dispatchThreads(threadsPerGrid: MTLSize(width: output.width, height: output.height, depth: 1),
                                                threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
                    }
                }
                if !pyramid { continue }
                if level == 0 || (level == 1 && !focus) {
                    encoder.setComputePipelineState(level == 0 ? (cavity ? gather : colorGather) : joined ? spreadJoined : spread)
                }
                for index in regions.indices {
                    let light = frame.light[index]
                    let input = level == 0 ? (enhanced?[index] ?? source) : light[level - 1]
                    let output = light[level]
                    if level == 0 || joined { frame.bind(index) }
                    if joined && level > 0 {
                        frame.table.setTexture(frame.light[1 - index][level - 1].gpuResourceID, index: 6)
                    }
                    frame.table.setTexture(input.gpuResourceID, index: 0)
                    frame.table.setTexture(output.gpuResourceID, index: 2)
                    encoder.dispatchThreads(threadsPerGrid: MTLSize(width: output.width, height: output.height, depth: 1),
                                            threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
                }
                if level == 0, let paneShadow {
                    try shade(encoder, frame: frame, slot: slot, depth: depth, paneShadow: paneShadow, residency: residency)
                }
                if level == 0, let costumes { try dressLight(encoder, frame: frame, costumes: costumes) }
            }
            if pyramid {
                encoder.barrier(afterEncoderStages: .dispatch, beforeEncoderStages: .dispatch, visibilityOptions: .device)
                encoder.setComputePipelineState(joined ? bloomJoined : bloom)
                for index in regions.indices {
                    let light = frame.light[index], shown = light[3]
                    if joined {
                        frame.bind(index)
                        frame.table.setTexture(frame.light[1 - index][2].gpuResourceID, index: 6)
                    }
                    frame.table.setTexture(light[1].gpuResourceID, index: 0)
                    frame.table.setTexture(shown.gpuResourceID, index: 2)
                    frame.table.setTexture(light[2].gpuResourceID, index: 4)
                    encoder.dispatchThreads(threadsPerGrid: MTLSize(width: shown.width, height: shown.height, depth: 1),
                                            threadsPerThreadgroup: MTLSize(width: 16, height: 8, depth: 1))
                }
            }
            if let costumes {
                try dress(encoder, frame: frame, source: source, enhanced: enhanced, depth: depth,
                          regions: regions, costumes: costumes, pyramid: pyramid)
            }
            encoder.barrier(afterStages: .dispatch, beforeQueueStages: .fragment, visibilityOptions: .device)
            encoder.endEncoding()
        }

        let bendCovers = bend.map { curve in
            regions.indices.allSatisfy {
                let a = curve[$0 * 2], v = curve[$0 * 2 + 1]
                return a.x == 0 || (a.x.isFinite && a.y.isFinite && a.z.isFinite &&
                    a.x > 0 && a.y >= 0 && a.z > a.y && a.z >= 1e-30 && a.z <= 1e30 && abs(v.w) == 1)
            }
        } ?? true
        let fullCover = bendCovers &&
            regions.allSatisfy { Int($0.z) == destination.width } &&
            regions.reduce(0, { $0 + Int($1.w) }) == destination.height
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = destination
        pass.colorAttachments[0].loadAction = fullCover ? .dontCare : .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(Double(backdrop.x), Double(backdrop.y), Double(backdrop.z), 1)
        pass.colorAttachments[0].storeAction = .store
        guard let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: pass) else { throw Failure.encoding }
        if outgoing != nil || enhanced != nil && !pyramid {
            encoder.barrier(afterQueueStages: .all, beforeStages: .fragment, visibilityOptions: .device)
        }
        let glowing = effects && !focus && regions.count == 2 &&
            (bend?.columns.0.x ?? 0) > 0 && (bend?.columns.2.x ?? 0) > 0
        let metered = meter != nil && measuredFilm != nil
        let direct = !metered && glowing && enhanced == nil &&
            regions.allSatisfy { Int($0.z) <= source.width && Int($0.w) <= Int($0.y) }
        let upscaled = !metered && !direct && glowing && enhanced == nil &&
            regions.allSatisfy { Int($0.z) > source.width || Int($0.w) > Int($0.y) }
        let fixed = upscaled && ceiling == 1 && cinematic
        let base = fixed ? (contrast ? restoreCavity : restore) : direct ? foldedDirect :
            upscaled ? (contrast ? foldedRestoreCavity : foldedRestore) : glowing ? foldedGlow : film
        let shading = try variant(of: base, shadowed: shaded, dressed: costumes != nil)
        let plain = try metered ? (shaded ? shadedMeasured() : measuredFilm) ?? shading.plain : shading.plain
        encoder.setRenderPipelineState(plain)
        let useSource = !direct && !upscaled
        let useHaze = metered || !glowing
        encoder.setArgumentTable(frame.table, stages: [.vertex, .fragment])
        if useSource { frame.table.setTexture(source.gpuResourceID, index: 4) }
        if enhanced == nil {
            frame.table.setTexture(shown[0].gpuResourceID, index: 0)
            if !pyramid {
                for slot in [1, 2, 6, 7] { frame.table.setTexture(source.gpuResourceID, index: slot) }
            }
        }
        if useHaze && !focus {
            frame.table.setTexture(source.gpuResourceID, index: 5)
        }
        for (index, region) in regions.enumerated() {
            let width = Int(region.z), height = Int(region.w)
            let top = index == 0 ? 0 : destination.height - height
            encoder.setViewport(MTLViewport(originX: 0, originY: Double(top), width: Double(width),
                                            height: Double(height), znear: 0, zfar: 1))
            encoder.setScissorRect(MTLScissorRect(x: 0, y: top, width: width, height: height))
            frame.bind(index)
            if let costumes { frame.wear(costumes[index], index) }
            if let image = enhanced?[index] {
                frame.table.setTexture(shown[index].gpuResourceID, index: 0)
                if !pyramid {
                    for slot in [1, 2, 6, 7] { frame.table.setTexture(image.gpuResourceID, index: slot) }
                }
            }
            if useHaze && focus {
                frame.table.setTexture(frame.haze[index][1].gpuResourceID, index: 5)
            }
            if pyramid {
                let light = frame.light[index], across = frame.light[joined ? 1 - index : index]
                for (slot, level) in [0, 3].enumerated() {
                    frame.table.setTexture(light[level].gpuResourceID, index: slot + 1)
                    frame.table.setTexture(across[level].gpuResourceID, index: slot + 6)
                }
            }
            if bend != nil {
                encoder.drawPrimitives(primitiveType: .triangleStrip, vertexStart: 0, vertexCount: 20)
            } else {
                encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3)
            }
            if joined {
                frame.table.setTexture((useHaze && focus ? frame.haze[1 - index][1] : source).gpuResourceID, index: 9)
                frame.table.setTexture(shown[enhanced == nil ? 0 : 1 - index].gpuResourceID, index: 10)
                encoder.setRenderPipelineState(shading.seam)
                encoder.drawPrimitives(primitiveType: .triangleStrip, vertexStart: 0, vertexCount: 38)
                encoder.setRenderPipelineState(plain)
            }
        }
        encoder.endEncoding()
    }
}
