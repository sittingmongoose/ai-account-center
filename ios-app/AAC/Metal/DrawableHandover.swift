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
    private var sealed: UInt64 = 0

    init?(device: any MTLDevice) {
        guard let queue = device.makeCommandQueue(), let drawn = device.makeEvent() else { return nil }
        self.queue = queue
        self.drawn = drawn
    }

    func seal(_ drawable: any CAMetalDrawable) -> Picture? {
        let pass = MTLRenderPassDescriptor()
        pass.colorAttachments[0].texture = drawable.texture
        pass.colorAttachments[0].loadAction = .load
        pass.colorAttachments[0].storeAction = .store
        pass.renderTargetWidth = 1
        pass.renderTargetHeight = 1
        guard let commands = queue.makeCommandBuffer() else { return nil }
        let number = sealed + 1
        commands.encodeWaitForEvent(drawn, value: number)
        guard let lastWriter = commands.makeRenderCommandEncoder(descriptor: pass) else { return nil }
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
