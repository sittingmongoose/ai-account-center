import IOSurface
import Metal
import ObjectiveC
import QuartzCore
import Synchronization

@main
struct HandoverChecks {
    static let rule = """
    iOS waits only for the signalled drawing when a picture goes straight to the glass \
    and only for the announced last writer when it composes, so every picture needs both
    """
    static let side = 64
    static let earlier: Float16 = 0.25
    static let finished: [Float16] = [0.5, 0.75, 1]
    static let rounds = 16
    static let sceneSide = 1024
    static let scene = """
    #include <metal_stdlib>
    using namespace metal;
    vertex float4 cover(uint corner [[vertex_id]]) {
        return float4(float2((corner << 1) & 2, corner & 2) * 2 - 1, 0, 1);
    }
    fragment half4 paint(float4 at [[position]]) {
        float value = at.x + at.y;
        for (int step = 0; step < 50; step++) value = fract(sin(value + step) * 43758.5453);
        return half4(value);
    }
    """

    struct System {
        let device = MTLCopyAllDevices().first!

        func look(at surface: IOSurfaceRef) -> Look {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: side, height: side,
                                                                      mipmapped: false)
            descriptor.usage = .shaderRead
            let picture = device.makeTexture(descriptor: descriptor, iosurface: surface, plane: 0)!
            let seen = device.makeBuffer(length: side * side * 8, options: .storageModeShared)!
            let read = device.makeCommandQueue()!.makeCommandBuffer()!
            let encoder = read.makeBlitCommandEncoder()!
            encoder.copy(from: picture, sourceSlice: 0, sourceLevel: 0, sourceOrigin: MTLOrigin(),
                         sourceSize: MTLSize(width: side, height: side, depth: 1), to: seen, destinationOffset: 0,
                         destinationBytesPerRow: side * 8, destinationBytesPerImage: side * side * 8)
            encoder.endEncoding()
            read.commit()
            return Look(read: read, seen: seen)
        }

        func finishLongerWork() {
            let scratch = device.makeBuffer(length: 256 << 20, options: .storageModePrivate)!
            let work = device.makeCommandQueue()!.makeCommandBuffer()!
            let encoder = work.makeBlitCommandEncoder()!
            for value in 0..<8 { encoder.fill(buffer: scratch, range: 0..<scratch.length, value: UInt8(value)) }
            encoder.endEncoding()
            work.commit()
            work.waitUntilCompleted()
        }
    }

    struct Look {
        let read: any MTLCommandBuffer
        let seen: any MTLBuffer

        func values() -> [Float16] {
            read.waitUntilCompleted()
            precondition(read.error == nil)
            let pixels = seen.contents().bindMemory(to: SIMD4<Float16>.self, capacity: side * side)
            return Set((0..<side * side).map { pixels[$0].x }).sorted()
        }
    }

    final class Display: Sendable {
        enum Word: Equatable { case drawn(Int), presented(Int) }

        private let words = Mutex([Word]())
        private let presented = DispatchSemaphore(value: 0)

        init(on device: any MTLDevice) {
            let picture = layer(on: device, opaque: false).nextDrawable()!, queue = device.makeMTL4CommandQueue()!
            let show = #selector(MTLDrawable.present as (any MTLDrawable) -> () -> Void)
            let shown = class_getInstanceMethod(object_getClass(picture), show)!
            let present = unsafeBitCast(method_getImplementation(shown), to: (@convention(c) (AnyObject, Selector) -> Void).self)
            let hearPicture: @convention(block) (AnyObject) -> Void = { [self] drawable in
                present(drawable, show)
                hear(.presented((drawable as! any MTLDrawable).drawableID))
                presented.signal()
            }
            method_setImplementation(shown, imp_implementationWithBlock(hearPicture))
            let end = #selector(MTL4CommandQueue.signalDrawable(_:))
            let ended = class_getInstanceMethod(object_getClass(queue), end)!
            let signal = unsafeBitCast(method_getImplementation(ended), to: (@convention(c) (AnyObject, Selector, AnyObject) -> Void).self)
            let hearDrawing: @convention(block) (AnyObject, AnyObject) -> Void = { [self] queue, drawable in
                hear(.drawn((drawable as! any MTLDrawable).drawableID))
                signal(queue, end, drawable)
            }
            method_setImplementation(ended, imp_implementationWithBlock(hearDrawing))
        }

        private func hear(_ word: Word) {
            words.withLock { $0.append(word) }
        }

        func waitForPictures(_ pictures: [any CAMetalDrawable]) {
            for _ in pictures {
                require(presented.wait(timeout: .now() + 2) == .success, "The system hears of a picture only once it is finished")
            }
            let heard = words.withLock { words in
                defer { words = [] }
                return words
            }
            for id in pictures.map(\.drawableID) {
                let order = heard.filter { $0 == .drawn(id) || $0 == .presented(id) }
                require(order == [.drawn(id), .presented(id)], "Nothing signals the drawing of picture \(id)")
            }
        }
    }

    static func main() throws {
        let device = MTLCreateSystemDefaultDevice()!
        let display = Display(on: device)
        let whole = finished.map { [$0] }
        let scene = try painter(on: device)
        for opaque in [false, true] {
            let free = try shown(on: device, display: display, opaque: opaque, held: false)
            require(free == whole, "The system shows \(free) instead of the finished pictures")
            for round in 0..<rounds {
                let held = try shown(on: device, display: display, opaque: opaque, held: true, closing: round % 2 == 1)
                require(held == whole, "The system shows \(held) while the pictures are still being drawn")
            }
            let unannounced = try shown(on: device, display: nil, opaque: opaque, held: true)
            require(unannounced == finished.map { _ in [earlier] }, "This check cannot tell a finished picture from an unfinished one")
            let late = try (0..<rounds).count { _ in try arrivesAfterTheNext(on: device, display: display, opaque: opaque, painting: scene) }
            require(late < rounds / 2, "The system gets a finished picture only after the next one is drawn, in \(late) of \(rounds) rounds")
        }
        print("\(device.name): \(rule), and gets both without a finished picture being held back")
    }

    static func require(_ holds: Bool, _ fault: @autoclosure () -> String) {
        guard holds else { fatalError("\(fault()). \(rule).") }
    }

    static func layer(on device: any MTLDevice, opaque: Bool) -> CAMetalLayer {
        let layer = DisplaySurface.composedByTheSystem(on: device)
        layer.isOpaque = opaque
        layer.drawableSize = CGSize(width: side, height: side)
        return layer
    }

    static func draw(_ value: Float16, into texture: any MTLTexture, with flight: MetalFlight) {
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = texture
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].clearColor = MTLClearColorMake(Double(value), Double(value), Double(value), 1)
        pass.colorAttachments[0].storeAction = .store
        flight.commandBuffer.makeRenderCommandEncoder(descriptor: pass)!.endEncoding()
    }

    static func shown(on device: any MTLDevice, display: Display?, opaque: Bool, held: Bool, closing: Bool = false) throws -> [[Float16]] {
        let queue = device.makeMTL4CommandQueue()!
        var flights: MetalFlights? = try MetalFlights(queue: queue)
        let metrics = flights!.metrics
        let layer = layer(on: device, opaque: opaque)
        let drawables = finished.map { _ in layer.nextDrawable()! }
        let drawn = DispatchSemaphore(value: 0)
        func submit(_ value: Float16, into drawable: any CAMetalDrawable, showing: Bool) throws {
            let flight = try flights!.begin()!
            if !showing { flight.residency.addAllocation(drawable.texture) }
            draw(value, into: drawable.texture, with: flight)
            try flights!.submit(flight, drawable: showing ? drawable : nil) { _ in drawn.signal() }
        }
        func wait() { for _ in drawables { precondition(drawn.wait(timeout: .now() + 10) == .success) } }
        for drawable in drawables { try submit(earlier, into: drawable, showing: false) }
        wait()
        let gate = device.makeSharedEvent()!
        if held { queue.waitForEvent(gate, value: 1) }
        for (value, drawable) in zip(finished, drawables) { try submit(value, into: drawable, showing: display != nil) }
        display?.waitForPictures(drawables)
        if closing { flights = nil }
        let system = System()
        let looks = drawables.map { system.look(at: $0.texture.iosurface!) }
        system.finishLongerWork()
        gate.signaledValue = 1
        wait()
        precondition(metrics.snapshot().completed == 2 * drawables.count && metrics.snapshot().failed == 0)
        return looks.map { $0.values() }
    }

    static func painter(on device: any MTLDevice) throws -> any MTLRenderPipelineState {
        let library = try device.makeLibrary(source: scene, options: nil)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = library.makeFunction(name: "cover")
        descriptor.fragmentFunction = library.makeFunction(name: "paint")
        descriptor.colorAttachments[0].pixelFormat = .rgba16Float
        return try device.makeRenderPipelineState(descriptor: descriptor)
    }

    static func arrivesAfterTheNext(on device: any MTLDevice, display: Display, opaque: Bool,
                                    painting scene: any MTLRenderPipelineState) throws -> Bool {
        let size = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: sceneSide, height: sceneSide,
                                                            mipmapped: false)
        size.usage = .renderTarget
        size.storageMode = .private
        let queue = device.makeMTL4CommandQueue()!
        let flights = try MetalFlights(queue: queue)
        let layer = layer(on: device, opaque: opaque)
        let pictures = finished.prefix(2).map { ($0, layer.nextDrawable()!) }
        let drawn = DispatchSemaphore(value: 0), gate = device.makeSharedEvent()!
        queue.waitForEvent(gate, value: 1)
        for (value, drawable) in pictures {
            let flight = try flights.begin()!, canvas = device.makeTexture(descriptor: size)!
            flight.residency.addAllocation(canvas)
            let pass = MTL4RenderPassDescriptor()
            pass.colorAttachments[0].texture = canvas
            pass.colorAttachments[0].loadAction = .dontCare
            pass.colorAttachments[0].storeAction = .store
            let encoder = flight.commandBuffer.makeRenderCommandEncoder(descriptor: pass)!
            encoder.setRenderPipelineState(scene)
            encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3)
            encoder.endEncoding()
            draw(value, into: drawable.texture, with: flight)
            try flights.submit(flight, drawable: drawable) { _ in drawn.signal() }
        }
        display.waitForPictures(pictures.map(\.1))
        let look = System().look(at: pictures[0].1.texture.iosurface!)
        gate.signaledValue = 1
        for _ in pictures { precondition(drawn.wait(timeout: .now() + 10) == .success) }
        precondition(look.values() == [finished[0]])
        let nextDrawn = flights.snapshot().completions(after: 0).map { $0.gpuStart + $0.gpu / 1000 }.max()!
        return look.read.gpuStartTime >= nextDrawn
    }
}
