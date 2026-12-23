import Metal
import MetalFX

@main
struct ScalerChecks {
    typealias Pixel = SIMD4<Float16>
    typealias Region = SIMD4<Int32>

    static func main() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeMTL4CommandQueue()
        else { fatalError("Metal 4 hardware required") }
        let scaler = DisplayScaler(device: device)
        let capabilities = scaler.capabilities
        print(device.name, capabilities)
        precondition(capabilities["metal4"] == device.supportsFamily(.metal4))
        precondition(capabilities["apple11"] == device.supportsFamily(.apple11))
        precondition(capabilities["spatial"] == MTLFXSpatialScalerDescriptor.supportsDevice(device))
        precondition(capabilities["temporal"] == MTLFXTemporalScalerDescriptor.supportsDevice(device))
        precondition(capabilities["temporalDenoised"] == MTLFXTemporalDenoisedScalerDescriptor.supportsDevice(device))
        precondition(capabilities["frameInterpolation"] == MTLFXFrameInterpolatorDescriptor.supportsDevice(device))
        precondition(capabilities["metal4Spatial"] == MTLFXSpatialScalerDescriptor.supportsMetal4FX(device))
        precondition(capabilities["metal4Temporal"] == MTLFXTemporalScalerDescriptor.supportsMetal4FX(device))
        precondition(capabilities["metal4TemporalDenoised"] == MTLFXTemporalDenoisedScalerDescriptor.supportsMetal4FX(device))
        precondition(capabilities["metal4FrameInterpolation"] == MTLFXFrameInterpolatorDescriptor.supportsMetal4FX(device))
        precondition(capabilities["metal4Spatial"] == true)

        func texture(_ width: Int, _ height: Int, format: MTLPixelFormat = .rgba16Float) -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: format, width: width, height: height, mipmapped: false
            )
            descriptor.storageMode = .shared
            descriptor.usage = [.shaderRead, .renderTarget]
            return device.makeTexture(descriptor: descriptor)!
        }

        func render(
            _ width: Int, rows: [Pixel], regions: [Region], expected: [Pixel], bottomEdge: Pixel? = nil
        ) throws -> [any MTLTexture] {
            let input = texture(width, rows.count)
            let pixels = rows.flatMap { Array(repeating: $0, count: width) }
            pixels.withUnsafeBytes {
                input.replace(region: MTLRegionMake2D(0, 0, width, rows.count), mipmapLevel: 0,
                              withBytes: $0.baseAddress!, bytesPerRow: width * MemoryLayout<Pixel>.stride)
            }
            let command = device.makeCommandBuffer()!
            let allocator = device.makeCommandAllocator()!
            let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
            residency.addAllocation(input)
            command.beginCommandBuffer(allocator: allocator)
            guard let outputs = scaler.scale(commandBuffer: command, source: input, regions: regions, residency: residency)
            else { fatalError("MetalFX failed for \(regions)") }
            precondition(outputs.count == expected.count)
            let isFullFrame = regions.count == 1 && Int(regions[0].y) == rows.count
            precondition(residency.allocationCount == 1 + outputs.count * (isFullFrame ? 1 : 2))
            let copy = command.makeComputeCommandEncoder()!
            copy.barrier(afterQueueStages: .all, beforeStages: .blit, visibilityOptions: .device)
            let readable = outputs.enumerated().map { index, output in
                precondition(output.width == Int(regions[index].z) && output.height == Int(regions[index].w))
                precondition(output.pixelFormat == .rgba16Float && output.storageMode == .private)
                precondition(output.usage.contains(.shaderRead))
                let result = texture(output.width, output.height)
                residency.addAllocation(result)
                copy.copy(sourceTexture: output, destinationTexture: result)
                return result
            }
            copy.endEncoding()
            residency.commit()
            for output in outputs { precondition(residency.containsAllocation(output)) }
            command.useResidencySet(residency)
            command.endCommandBuffer()
            let event = device.makeSharedEvent()!
            queue.commit([command])
            queue.signalEvent(event, value: 1)
            withExtendedLifetime((allocator, residency, input, command)) {
                precondition(event.wait(untilSignaledValue: 1, timeoutMS: 10_000))
            }
            for (index, result) in readable.enumerated() {
                var values = [Pixel](repeating: .zero, count: result.width * result.height)
                values.withUnsafeMutableBytes {
                    result.getBytes($0.baseAddress!, bytesPerRow: result.width * MemoryLayout<Pixel>.stride,
                                    from: MTLRegionMake2D(0, 0, result.width, result.height), mipmapLevel: 0)
                }
                for (offset, value) in values.enumerated() {
                    precondition(value.w == 1)
                    let y = offset / result.width
                    if bottomEdge != nil && y > 0 && y < result.height - 1 { continue }
                    let target = y == 0 ? expected[index] : bottomEdge ?? expected[index]
                    for channel in 0..<3 {
                        let tolerance = max(0.001, target[channel] * 0.03)
                        precondition(abs(value[channel] - target[channel]) < tolerance,
                                     "Panel \(index), pixel \(offset) expected \(target), got \(value)")
                    }
                }
            }
            return outputs
        }

        let top = Pixel(3, 0.25, 0, 1)
        let bottom = Pixel(0, 0.5, 2, 1)
        let hinge = Pixel(0, 8, 0, 1)
        let split = [Region(0, 64, 192, 96), Region(69, 64, 192, 96)]
        let upper = Array(repeating: top, count: 64)
        let lower = Array(repeating: bottom, count: 64)
        let gap = Array(repeating: hinge, count: 5)

        let source = texture(128, 133)
        let command = device.makeCommandBuffer()!
        let allocator = device.makeCommandAllocator()!
        let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
        command.beginCommandBuffer(allocator: allocator)
        func expectFallback(_ regions: [Region], input: (any MTLTexture)? = nil) {
            let result = scaler.scale(commandBuffer: command, source: input ?? source, regions: regions, residency: residency)
            precondition(result == nil)
            precondition(residency.allocationCount == 0)
        }
        scaler.isEnabled = false
        expectFallback(split)
        scaler.isEnabled = true
        expectFallback(split, input: texture(128, 133, format: .rgba8Unorm))
        expectFallback([])
        expectFallback(split + [split[0]])
        expectFallback([Region(-1, 64, 192, 96)])
        expectFallback([Region(0, 0, 192, 96)])
        expectFallback([Region(70, 64, 192, 96)])
        expectFallback([Region(.max, .max, 192, 96)])
        expectFallback([Region(0, 64, 127, 96)])
        expectFallback([Region(0, 64, 192, 63)])
        expectFallback([Region(0, 64, .max, 96)])
        expectFallback([split[0], Region(63, 64, 192, 96)])
        command.endCommandBuffer()

        let first = try render(128, rows: upper + gap + lower, regions: split, expected: [top, bottom])
        precondition(first[0] !== first[1])
        let adjacent = [split[0], Region(64, 64, 192, 96)]
        let second = try render(128, rows: lower + upper, regions: adjacent, expected: [bottom, top])
        precondition(first[0] === second[0] && first[1] === second[1])
        let different = [Region(69, 63, 211, 104), split[0]]
        let third = try render(128, rows: upper + gap + lower, regions: different, expected: [bottom, top])
        precondition(third[0] !== first[0] && third[1] === first[1])
        let single = try render(128, rows: lower, regions: [split[0]], expected: [bottom])
        let replacement = try render(128, rows: upper, regions: [split[0]], expected: [top])
        precondition(single[0] === replacement[0])
        let wider = try render(144, rows: lower, regions: [split[0]], expected: [bottom])
        precondition(wider[0] !== replacement[0])
        let taller = try render(144, rows: upper, regions: [Region(0, 64, 192, 105)], expected: [top])
        precondition(taller[0] !== wider[0])
        _ = try render(128, rows: gap + upper + lower + gap, regions: [Region(5, 128, 192, 192)],
                       expected: [top], bottomEdge: bottom)
        let resized = try render(144, rows: upper + gap, regions: [Region(0, 64, 288, 128)], expected: [top])
        precondition(single[0] !== resized[0])
        print("MetalFX display scaler checks passed")
    }
}
