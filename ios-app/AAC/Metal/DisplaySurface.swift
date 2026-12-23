import Metal
import QuartzCore

enum DisplaySurface {
    static func composedByTheSystem(on device: (any MTLDevice)?) -> CAMetalLayer {
        let layer = CAMetalLayer()
        layer.device = device
        layer.pixelFormat = .rgba16Float
        layer.colorspace = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)
        layer.isOpaque = false
        layer.maximumDrawableCount = 3
        layer.framebufferOnly = true
        return layer
    }
}
