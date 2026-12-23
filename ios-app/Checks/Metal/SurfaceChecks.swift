import Metal
import QuartzCore

@main
enum SurfaceChecks {
    static func main() {
        let layer = DisplaySurface.composedByTheSystem(on: MTLCreateSystemDefaultDevice())
        precondition(!layer.isOpaque, "iOS shows an opaque picture without composing it and then drops every second one")
        precondition(layer.maximumDrawableCount == 3 && layer.framebufferOnly)
        precondition(layer.pixelFormat == .rgba16Float && layer.colorspace?.name == CGColorSpace.extendedLinearSRGB)
        print("Surface checks passed")
    }
}
