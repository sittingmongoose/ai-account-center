import IOSurface
import Metal
import ObjectiveC
import QuartzCore

@main
struct HandoverChecks {
    static let side = 64
    static let earlier: Float16 = 0.25
    static let finished: [Float16] = [0.5, 0.75, 1]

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

    static func main() throws {
        let device = MTLCreateSystemDefaultDevice()!
        let heard = announcements(of: object_getClass(layer(on: device).nextDrawable()!)!)
        let whole = finished.map { [$0] }
        let free = try shown(on: device, heard: heard, held: false)
        precondition(free == whole, "The system shows \(free) instead of the finished pictures")
        for round in 0..<16 {
            let held = try shown(on: device, heard: heard, held: true, closing: round % 2 == 1)
            precondition(held == whole, "The system shows \(held) while the pictures are still being drawn")
        }
        print("\(device.name): the system hears of every picture before it is finished and waits for it")
    }

    static func announcements(of owner: AnyClass) -> DispatchSemaphore {
        let heard = DispatchSemaphore(value: 0)
        let selector = #selector(MTLDrawable.present as (any MTLDrawable) -> () -> Void)
        let method = class_getInstanceMethod(owner, selector)!
        typealias Present = @convention(c) (AnyObject, Selector) -> Void
        let present = unsafeBitCast(method_getImplementation(method), to: Present.self)
        let announce: @convention(block) (AnyObject) -> Void = {
            present($0, selector)
            heard.signal()
        }
        method_setImplementation(method, imp_implementationWithBlock(announce))
        return heard
    }

    static func layer(on device: any MTLDevice) -> CAMetalLayer {
        let layer = DisplaySurface.composedByTheSystem(on: device)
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

    static func shown(on device: any MTLDevice, heard: DispatchSemaphore, held: Bool, closing: Bool = false) throws -> [[Float16]] {
        let queue = device.makeMTL4CommandQueue()!
        var flights: MetalFlights? = try MetalFlights(queue: queue)
        let metrics = flights!.metrics
        let layer = layer(on: device)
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
        for (value, drawable) in zip(finished, drawables) { try submit(value, into: drawable, showing: true) }
        for _ in drawables {
            precondition(heard.wait(timeout: .now() + 2) == .success, "The system hears of a picture only once it is finished")
        }
        if closing { flights = nil }
        let system = System()
        let looks = drawables.map { system.look(at: $0.texture.iosurface!) }
        system.finishLongerWork()
        gate.signaledValue = 1
        wait()
        precondition(metrics.snapshot().completed == 2 * drawables.count && metrics.snapshot().failed == 0)
        return looks.map { $0.values() }
    }
}
