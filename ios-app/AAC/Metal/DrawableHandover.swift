import Metal
import QuartzCore

nonisolated final class DrawableHandover {
    struct Picture {
        fileprivate let drawable: any CAMetalDrawable
        fileprivate let commands: any MTLCommandBuffer
        fileprivate let number: UInt64
    }

    private let queue: any MTLCommandQueue
    private let drawn: any MTLEvent
    private let changesNothing: any MTLComputePipelineState
    private var sealed: UInt64 = 0

    init?(device: any MTLDevice) {
        guard let queue = device.makeCommandQueue(), let drawn = device.makeEvent(),
              let library = try? device.makeLibrary(source: "kernel void changesNothing() {}", options: nil),
              let kernel = library.makeFunction(name: "changesNothing"),
              let changesNothing = try? device.makeComputePipelineState(function: kernel) else { return nil }
        self.queue = queue
        self.drawn = drawn
        self.changesNothing = changesNothing
    }

    func seal(_ drawable: any CAMetalDrawable) -> Picture? {
        guard let commands = queue.makeCommandBuffer() else { return nil }
        let number = sealed + 1, once = MTLSize(width: 1, height: 1, depth: 1)
        commands.encodeWaitForEvent(drawn, value: number)
        guard let lastWriter = commands.makeComputeCommandEncoder() else { return nil }
        lastWriter.useResource(drawable.texture, usage: .write)
        lastWriter.setComputePipelineState(changesNothing)
        lastWriter.dispatchThreadgroups(once, threadsPerThreadgroup: once)
        lastWriter.endEncoding()
        commands.present(drawable)
        sealed = number
        return Picture(drawable: drawable, commands: commands, number: number)
    }

    func present(_ picture: Picture, after work: any MTL4CommandQueue) {
        work.signalDrawable(picture.drawable)
        work.signalEvent(drawn, value: picture.number)
        picture.commands.commit()
    }
}
