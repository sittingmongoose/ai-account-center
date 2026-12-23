import Metal
import MetalFX

final class DisplayScaler {
    private struct Panel {
        let scaler: any MTL4FXSpatialScaler
        let crop: (any MTLTexture)?
        let output: any MTLTexture
    }

    private let device: any MTLDevice
    private let compiler: (any MTL4Compiler)?
    private var outputs: [any MTLTexture] = []
    private var panels: [Panel] = [] {
        didSet { outputs = panels.map(\.output) }
    }
    let capabilities: [String: Bool]
    var isEnabled = true

    init(device: any MTLDevice) {
        self.device = device
        let metal4 = device.supportsFamily(.metal4)
        let spatial = MTLFXSpatialScalerDescriptor.supportsMetal4FX(device)
        capabilities = [
            "spatial": MTLFXSpatialScalerDescriptor.supportsDevice(device),
            "temporal": MTLFXTemporalScalerDescriptor.supportsDevice(device),
            "temporalDenoised": MTLFXTemporalDenoisedScalerDescriptor.supportsDevice(device),
            "frameInterpolation": MTLFXFrameInterpolatorDescriptor.supportsDevice(device),
            "metal4": metal4,
            "metal4Spatial": spatial,
            "metal4Temporal": MTLFXTemporalScalerDescriptor.supportsMetal4FX(device),
            "metal4TemporalDenoised": MTLFXTemporalDenoisedScalerDescriptor.supportsMetal4FX(device),
            "metal4FrameInterpolation": MTLFXFrameInterpolatorDescriptor.supportsMetal4FX(device),
            "apple11": device.supportsFamily(.apple11)
        ]
        compiler = metal4 && spatial ? try? device.makeCompiler(descriptor: MTL4CompilerDescriptor()) : nil
    }

    func discard() { panels = [] }

    func scale(
        commandBuffer: any MTL4CommandBuffer,
        source: any MTLTexture,
        regions: [SIMD4<Int32>],
        residency: any MTLResidencySet,
        retain: ((Any) -> Void)? = nil
    ) -> [any MTLTexture]? {
        guard isEnabled, let compiler, commandBuffer.device === device, source.device === device,
              residency.device === device, source.textureType == .type2D, source.pixelFormat == .rgba16Float,
              !source.isFramebufferOnly, source.storageMode != .memoryless,
              (1...2).contains(regions.count) else { return nil }

        for region in regions {
            guard region.x >= 0, region.y > 0, Int(region.x) + Int(region.y) <= source.height,
                  Int(region.z) >= source.width, region.w >= region.y,
                  region.z <= 16_384, region.w <= 16_384 else { return nil }
        }
        if regions.count == 2 {
            let a = regions[0], b = regions[1]
            guard a.x + a.y <= b.x || b.x + b.y <= a.x else { return nil }
        }

        for (index, region) in regions.enumerated() {
            if index < panels.count {
                let panel = panels[index]
                if panel.scaler.inputWidth == source.width, panel.scaler.inputHeight == Int(region.y),
                   panel.output.width == Int(region.z), panel.output.height == Int(region.w),
                   (panel.crop == nil) == canUseDirectly(source, with: panel.scaler) {
                    continue
                }
            }
            guard let panel = makePanel(source: source, region: region, compiler: compiler) else { return nil }
            if index < panels.count {
                panels[index] = panel
            } else {
                panels.append(panel)
            }
        }
        if panels.count > regions.count { panels.removeLast() }

        if panels.contains(where: { $0.crop != nil }) {
            guard let copy = commandBuffer.makeComputeCommandEncoder() else { return nil }
            for (index, panel) in panels.enumerated() {
                guard let crop = panel.crop else { continue }
                residency.addAllocation(crop)
                copy.copy(
                    sourceTexture: source, sourceSlice: 0, sourceLevel: 0,
                    sourceOrigin: MTLOrigin(x: 0, y: Int(regions[index].x), z: 0),
                    sourceSize: MTLSize(width: crop.width, height: crop.height, depth: 1),
                    destinationTexture: crop, destinationSlice: 0, destinationLevel: 0,
                    destinationOrigin: MTLOrigin()
                )
            }
            copy.barrier(afterStages: .blit, beforeQueueStages: .all, visibilityOptions: .device)
            copy.endEncoding()
        }
        for panel in panels {
            residency.addAllocation(panel.output)
            panel.scaler.colorTexture = panel.crop ?? source
            panel.scaler.encode(commandBuffer: commandBuffer)
        }
        retain?(panels)
        return outputs
    }

    private func canUseDirectly(_ source: any MTLTexture, with scaler: any MTL4FXSpatialScaler) -> Bool {
        source.height == scaler.inputHeight && source.usage.contains(scaler.colorTextureUsage)
    }

    private func makePanel(
        source: any MTLTexture, region: SIMD4<Int32>, compiler: any MTL4Compiler
    ) -> Panel? {
        let descriptor = MTLFXSpatialScalerDescriptor()
        descriptor.inputWidth = source.width
        descriptor.inputHeight = Int(region.y)
        descriptor.outputWidth = Int(region.z)
        descriptor.outputHeight = Int(region.w)
        descriptor.colorTextureFormat = .rgba16Float
        descriptor.outputTextureFormat = .rgba16Float
        descriptor.colorProcessingMode = .hdr
        guard let scaler = descriptor.makeSpatialScaler(device: device, compiler: compiler),
              let output = texture(width: descriptor.outputWidth, height: descriptor.outputHeight,
                                   usage: scaler.outputTextureUsage.union(.shaderRead)) else { return nil }
        scaler.inputContentWidth = descriptor.inputWidth
        scaler.inputContentHeight = descriptor.inputHeight
        scaler.outputTexture = output
        if canUseDirectly(source, with: scaler) {
            return Panel(scaler: scaler, crop: nil, output: output)
        }
        guard let crop = texture(width: descriptor.inputWidth, height: descriptor.inputHeight,
                                 usage: scaler.colorTextureUsage) else { return nil }
        return Panel(scaler: scaler, crop: crop, output: output)
    }

    private func texture(width: Int, height: Int, usage: MTLTextureUsage) -> (any MTLTexture)? {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false
        )
        descriptor.storageMode = .private
        descriptor.usage = usage
        return device.makeTexture(descriptor: descriptor)
    }
}
