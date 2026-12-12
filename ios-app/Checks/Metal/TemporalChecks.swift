import Foundation
import Metal
import MetalFX
import simd

@main
struct TemporalChecks {
    typealias Region = SIMD4<Int32>
    typealias Pixel = SIMD4<Float16>

    static func read<T>(_ texture: any MTLTexture, zero: T) -> [T] {
        var data = Array(repeating: zero, count: texture.width * texture.height)
        data.withUnsafeMutableBytes {
            texture.getBytes($0.baseAddress!, bytesPerRow: texture.width * MemoryLayout<T>.stride,
                             from: MTLRegionMake2D(0, 0, texture.width, texture.height), mipmapLevel: 0)
        }
        return data
    }

    static func main() throws {
        let device = MTLCreateSystemDefaultDevice()!
        let queue = device.makeMTL4CommandQueue()!
        let path = CommandLine.arguments.dropFirst().first ?? "glass.metallib"
        let library = try device.makeLibrary(URL: URL(fileURLWithPath: path))
        let glass = try TemporalGlass(device: device, library: library)
        let width = 128
        let duo = [Region(2, 96, 192, 144), Region(103, 80, 192, 120)]
        let single = [Region(0, 96, 256, 192)]
        let projection = simd_float4x4(columns: (
            SIMD4(1, 0, 0, 0), SIMD4(0, 1, 0, 0), SIMD4(0, 0, -2, -1), SIMD4(0, 0, -3, 0)
        ))
        func camera(_ direction: Float) -> simd_float4x4 {
            var view = matrix_identity_float4x4
            view.columns.3.x = direction * 0.125
            view.columns.3.y = direction * 0.25
            return projection * view
        }
        func texture(_ format: MTLPixelFormat, _ w: Int, _ h: Int) -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: format, width: w, height: h, mipmapped: false)
            descriptor.storageMode = .shared
            descriptor.usage = [.shaderRead, .renderTarget]
            return device.makeTexture(descriptor: descriptor)!
        }
        for bad in [[], duo + single, [duo[0], duo[0]], [Region(-1, 20, 256, 40)],
                    [Region(0, 0, 256, 1)], [Region(0, 20, 127, 30)], [Region(.max, .max, .max, .max)]] {
            precondition(glass.prepare(width: width, regions: bad, reset: false) == nil)
        }

        var commands: [any MTL4CommandBuffer] = []
        var verify: [() -> Void] = []
        func submit() {
            let event = device.makeSharedEvent()!
            queue.commit(commands)
            queue.signalEvent(event, value: 1)
            precondition(event.wait(untilSignaledValue: 1, timeoutMS: 10_000))
            for check in verify { check() }
            verify.removeAll()
            commands.removeAll()
        }

        func render(_ regions: [Region], slot: Int, reset: Bool = false, restart: Bool = false,
                    translation: Float = 0, expectedMotion: Float = 0, moving: Bool = false,
                    vanished: Bool = false) throws -> [any MTLTexture] {
            guard let jitter = glass.prepare(width: width, regions: regions, reset: reset) else {
                fatalError("Temporal scaling unavailable on \(device.name)")
            }
            precondition(abs(jitter.x) < 0.5 && abs(jitter.y) < 0.5)
            if restart { precondition(jitter.x == 0 && abs(jitter.y + 1 / 6) < 0.0001) }
            let height = regions.map { Int($0.x + $0.y) }.max()!
            let color = texture(.rgba16Float, width, height)
            let depth = texture(.depth32Float, width, height)
            var pixels = Array(repeating: Pixel(0, 8, 0, 1), count: width * height)
            var distances = Array(repeating: Float(0.75), count: pixels.count)
            for (index, r) in regions.enumerated() {
                for y in 0..<Int(r.y) {
                    for x in 0..<width {
                        let i = (Int(r.x) + y) * width + x
                        let dx = Float(x) + 0.5 - 64 - jitter.x
                        let dy = Float(y) + 0.5 - 48 - jitter.y
                        let spot = Float16(exp(-(dx * dx + dy * dy) / 32))
                        pixels[i] = index == 0 ? Pixel(0.25, spot, 0, 1) : Pixel(0, 0, 1.5, 1)
                        if x < 32 { distances[i] = 0.25 }
                        if y == 20 {
                            if x == 40 { pixels[i] = Pixel(0.4, 0.3, 0.1, 0.5) }
                            if x == 60 { pixels[i] = Pixel(2, 0.3, 0.1, 1) }
                            if x == 80 && moving { pixels[i] = Pixel(0.3, 0.6, 0.9, 1) }
                        }
                    }
                }
            }
            let bounds = MTLRegionMake2D(0, 0, width, height)
            pixels.withUnsafeBytes {
                color.replace(region: bounds, mipmapLevel: 0, withBytes: $0.baseAddress!, bytesPerRow: width * 8)
            }
            distances.withUnsafeBytes {
                depth.replace(region: bounds, mipmapLevel: 0, withBytes: $0.baseAddress!, bytesPerRow: width * 4)
            }
            let command = device.makeCommandBuffer()!
            let allocator = device.makeCommandAllocator()!
            let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
            command.beginCommandBuffer(allocator: allocator)
            let views = regions.indices.map { camera($0 == 0 ? translation : -translation) }
            let outputs = try glass.scale(commandBuffer: command, residency: residency, slot: slot,
                                          source: color, depth: depth, regions: regions, projections: views)!
            precondition(outputs.count == regions.count)
            let copy = command.makeComputeCommandEncoder()!
            copy.barrier(afterQueueStages: .all, beforeStages: .blit, visibilityOptions: .device)
            let inputs = residency.allAllocations.compactMap { $0 as? any MTLTexture }
            func snapshot(_ source: any MTLTexture) -> any MTLTexture {
                precondition(residency.containsAllocation(source))
                let target = texture(source.pixelFormat, source.width, source.height)
                residency.addAllocation(target)
                copy.copy(sourceTexture: source, destinationTexture: target)
                return target
            }
            let samples = outputs.map(snapshot)
            let motion = regions.map { r in snapshot(inputs.first { $0.pixelFormat == .rg16Float && $0.height == Int(r.y) }!) }
            let masks = regions.map { r in snapshot(inputs.first { $0.pixelFormat == .r8Unorm && $0.height == Int(r.y) }!) }
            copy.endEncoding()
            residency.commit()
            command.useResidencySet(residency)
            command.endCommandBuffer()
            commands.append(command)
            verify.append {
                withExtendedLifetime((allocator, residency, inputs)) {}
                for (index, r) in regions.enumerated() {
                    let vectors = read(motion[index], zero: SIMD2<Float16>.zero)
                    let mask = read(masks[index], zero: UInt8.zero)
                    if restart {
                        precondition(mask.allSatisfy { $0 == 255 } && vectors.allSatisfy { $0 == .zero })
                    } else {
                        let sign = index == 0 ? expectedMotion : -expectedMotion
                        for x in [24, 64] {
                            let v = SIMD2<Float>(vectors[30 * width + x])
                            let distance: Float = x < 32 ? 1.2 : 2
                            let expected = SIMD2<Float>(8, -Float(r.y) / 8) * sign / distance
                            precondition(simd_distance(v, expected) < 0.01, "Expected \(expected), got \(v)")
                        }
                        if index == 0 {
                            precondition(mask[30 * width + 100] < 5)
                            for x in [40, 60] { precondition(mask[20 * width + x] > 240) }
                            if moving || vanished { precondition(mask[20 * width + 80] > 240) }
                            if expectedMotion > 0 { precondition(mask[30 * width + width - 1] == 255) }
                        }
                    }
                    let sample = samples[index]
                    precondition(sample.width == Int(r.z) && sample.height == Int(r.w))
                    let data = read(sample, zero: Pixel.zero)
                    for y in [0, sample.height - 1] {
                        let p = data[y * sample.width + sample.width / 2]
                        let target = index == 0 ? Pixel(0.25, 0, 0, 1) : Pixel(0, 0, 1.5, 1)
                        precondition(simd_distance(SIMD4<Float>(p), SIMD4<Float>(target)) < 0.06, "Panel \(index): \(p)")
                    }
                    if regions.count == 1 {
                        var center = SIMD2<Float>.zero
                        var weight: Float = 0
                        for y in 64..<128 {
                            for x in 96..<160 {
                                let w = Float(data[y * sample.width + x].y)
                                center += SIMD2(Float(x) + 0.5, Float(y) + 0.5) * w
                                weight += w
                            }
                        }
                        let offset = center / weight / 2 - SIMD2<Float>(64, 48)
                        precondition(simd_length(offset) < 0.025, "Jitter \(jitter) left \(offset) input pixels of drift")
                    }
                }
            }
            if commands.count == 3 { submit() }
            return outputs
        }

        let first = try render(duo, slot: 0, restart: true, translation: 1)
        let second = try render(duo, slot: 1, expectedMotion: 1, moving: true)
        let third = try render(duo, slot: 2, vanished: true)
        let reused = try render(duo, slot: 0, reset: true, restart: true)
        precondition(first[0] !== first[1] && first[0] !== second[0] && second[0] !== third[0])
        precondition(first[0] === reused[0] && first[1] === reused[1])
        let shifted = [Region(0, 96, 192, 144), Region(96, 80, 192, 120)]
        let moved = try render(shifted, slot: 1, restart: true)
        precondition(moved[0] === second[0] && moved[1] === second[1])
        precondition(glass.prepare(width: width, regions: shifted, reset: false) != nil)
        _ = try render(shifted, slot: 2, restart: true)
        for i in 0..<35 { _ = try render(single, slot: i % 3, restart: i == 0) }
        if !commands.isEmpty { submit() }
        print("Temporal MetalFX checks passed on \(device.name)")
    }
}
