import Metal
import Synchronization

@main
struct FinishChecks {
    typealias Pixel = SIMD4<Float16>
    typealias Region = SIMD4<Int32>

    static func main() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeMTL4CommandQueue() else {
            fatalError("Metal 4 GPU required")
        }
        let library = try device.makeLibrary(URL: URL(fileURLWithPath: CommandLine.arguments[1]))
        let finish = try MetalFinish(device: device, library: library)
        let command = device.makeCommandBuffer()!
        let allocator = device.makeCommandAllocator()!
        let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())

        func begin() {
            allocator.reset()
            residency.removeAllAllocations()
            command.beginCommandBuffer(allocator: allocator)
        }

        @discardableResult
        func submit() -> Double {
            residency.commit()
            command.useResidencySet(residency)
            command.endCommandBuffer()
            let elapsed = Mutex(0.0)
            let semaphore = DispatchSemaphore(value: 0)
            let options = MTL4CommitOptions()
            options.addFeedbackHandler { feedback in
                if let error = feedback.error { fatalError(error.localizedDescription) }
                elapsed.withLock { $0 = (feedback.gpuEndTime - feedback.gpuStartTime) * 1000 }
                semaphore.signal()
            }
            queue.commit([command], options: options)
            precondition(semaphore.wait(timeout: .now() + 10) == .success)
            return elapsed.withLock { $0 }
        }

        func color(_ width: Int, _ height: Int, _ pixels: [Pixel]? = nil) -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false
            )
            descriptor.storageMode = .shared
            descriptor.usage = pixels == nil ? .renderTarget : .shaderRead
            let texture = device.makeTexture(descriptor: descriptor)!
            if let pixels {
                precondition(pixels.count == width * height)
                pixels.withUnsafeBytes {
                    texture.replace(region: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0,
                                    withBytes: $0.baseAddress!, bytesPerRow: width * MemoryLayout<Pixel>.stride)
                }
            }
            return texture
        }

        func depth(_ width: Int, _ height: Int, _ values: [Float]) -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: .depth32Float, width: width, height: height, mipmapped: false
            )
            descriptor.storageMode = .private
            descriptor.usage = [.shaderRead, .renderTarget]
            let texture = device.makeTexture(descriptor: descriptor)!
            precondition(values.count == width * height)
            let buffer = values.withUnsafeBytes {
                device.makeBuffer(bytes: $0.baseAddress!, length: $0.count, options: .storageModeShared)!
            }
            begin()
            residency.addAllocation(texture)
            residency.addAllocation(buffer)
            let encoder = command.makeComputeCommandEncoder()!
            encoder.copy(sourceBuffer: buffer, sourceOffset: 0, sourceBytesPerRow: width * 4,
                         sourceBytesPerImage: width * height * 4,
                         sourceSize: MTLSize(width: width, height: height, depth: 1),
                         destinationTexture: texture, destinationSlice: 0, destinationLevel: 0,
                         destinationOrigin: MTLOrigin())
            encoder.endEncoding()
            submit()
            return texture
        }

        func read(_ texture: any MTLTexture) -> [Pixel] {
            var pixels = [Pixel](repeating: .zero, count: texture.width * texture.height)
            pixels.withUnsafeMutableBytes {
                texture.getBytes($0.baseAddress!, bytesPerRow: texture.width * MemoryLayout<Pixel>.stride,
                                 from: MTLRegionMake2D(0, 0, texture.width, texture.height), mipmapLevel: 0)
            }
            return pixels
        }

        func render(_ source: any MTLTexture, _ z: any MTLTexture, _ target: any MTLTexture,
                    _ regions: [Region], slot: Int = 0, enhanced: [any MTLTexture]? = nil,
                    limit: Float = 1, cinematic: Bool = false, effects: Bool = true,
                    quality: Float = 1, jitter: SIMD2<Float> = .zero) throws {
            for texture in [source, z, target] + (enhanced ?? []) { residency.addAllocation(texture) }
            try finish.encode(commandBuffer: command, residency: residency, slot: slot, source: source,
                              depth: z, regions: regions, enhanced: enhanced, destination: target,
                              limit: limit, cinematic: cinematic, effects: effects, quality: quality, jitter: jitter)
        }

        let side = 96
        let size = side * side
        let full = [Region(0, 96, 96, 96)]
        let flat = depth(side, side, Array(repeating: 0.98, count: size))
        let target = color(side, side)
        let bright = color(side, side, Array(repeating: Pixel(12, 3, 1, 1), count: size))
        let targets = [target, color(side, side), color(side, side)]
        let limits: [Float] = [1, 1.4001, 4]
        begin()
        for slot in 0..<3 {
            try render(bright, flat, targets[slot], full, slot: slot, limit: limits[slot], cinematic: true)
        }
        submit()
        var previous: Float16 = 0
        for (index, texture) in targets.enumerated() {
            let pixels = read(texture)
            for pixel in pixels {
                precondition(pixel.x > previous && Float(pixel.x) <= limits[index] && pixel.w == 1)
                precondition(pixel.x > pixel.y && pixel.y > pixel.z && pixel.z >= 0)
            }
            previous = pixels[0].x
        }
        precondition(previous > 2)

        let regions = [Region(1, 37, 143, 49), Region(38, 56, 143, 77)]
        let duo = color(143, 131)
        let panels = color(side, side, (0..<size).map {
            let row = $0 / side
            if row == 0 || row >= 94 { return Pixel(0, 10, 0, 1) }
            return row < 38 ? Pixel(2, 0, 0, 1) : .zero
        })
        begin()
        try render(panels, flat, duo, regions)
        submit()
        let split = read(duo)
        for (i, pixel) in split.enumerated() {
            if i / 143 < 49 {
                precondition(pixel.x > 0.8 && pixel.y < 0.3 && pixel.y == pixel.z && pixel.w == 1)
            } else {
                precondition(pixel == .zero)
            }
        }

        let coverage = color(side, side, (0..<size).map {
            Pixel(4, 0, 0, $0 / side < 38 ? 0.25 : 0.5)
        })
        let scaled = [color(143, 49, Array(repeating: Pixel(0, 0.1, 0, 1), count: 143 * 49)),
                      color(143, 77, Array(repeating: Pixel(0, 0, 0.25, 1), count: 143 * 77))]
        begin()
        try render(coverage, flat, duo, regions, enhanced: scaled, jitter: SIMD2(0.25, 0.5))
        submit()
        for (i, pixel) in read(duo).enumerated() {
            let row = i / 143
            if row < 49 {
                precondition(pixel.x == 0 && pixel.y > 0.09 && pixel.z == 0 && pixel.w == 0.25)
            } else if row >= 54 {
                precondition(pixel.x == 0 && pixel.y == 0 && pixel.z > 0.23 && pixel.w == 0.5)
            } else {
                precondition(pixel == .zero)
            }
        }

        let black = color(side, side, Array(repeating: Pixel(0, 0, 0, 1), count: size))
        let edge = color(side, side, (0..<size).map { $0 % side < 48 ? .zero : Pixel(0, 0, 0, 1) })
        begin()
        try render(edge, flat, target, full, enhanced: [black], cinematic: true,
                   effects: false, jitter: SIMD2(0.25, 0))
        submit()
        let shifted = read(target)
        precondition(shifted[46] == .zero && abs(shifted[47].w - 0.25) < 0.001 && shifted[48].w == 1)

        let spot = color(side, side, (0..<size).map {
            abs($0 % side - 48) < 6 && abs($0 / side - 48) < 6 ? Pixel(5, 2, 1, 1) : .zero
        })
        begin()
        try render(spot, flat, target, full, limit: 3)
        submit()
        let glow = read(target)
        let center = 48 * side + 48
        precondition(glow[center].x > 1 && glow[center + 8].x > glow[center + 20].x)
        precondition(glow[center + 20].x > 0 && glow[center + 20].w > 0 && glow[0] == .zero)
        begin()
        try render(spot, flat, target, full, effects: false)
        submit()
        let bare = read(target)
        precondition(bare[center].x <= 1 && bare[center + 8] == .zero)

        let wall = color(192, 192)
        let stripes = color(side, side, (0..<size).map {
            $0 % side < 48 ? Pixel(0.1, 0.1, 0.1, 1) : Pixel(0.4, 0.4, 0.4, 1)
        })
        begin()
        try render(stripes, flat, wall, [Region(0, 96, 192, 192)], effects: false)
        submit()
        let restored = read(wall)
        precondition(restored[95].x < 0.165 && restored[96].x > 0.32)
        precondition(restored.allSatisfy { $0.x > 0.04 && $0.x < 0.45 && $0.w == 1 })

        let gray = color(side, side, Array(repeating: Pixel(0.3, 0.3, 0.3, 1), count: size))
        let stepped = depth(side, side, (0..<size).map { $0 % side < 48 ? 0.979 : 0.98 })
        begin()
        try render(gray, stepped, target, full)
        submit()
        let contact = read(target)
        precondition(contact[center + 3].x < contact[center + 32].x - 0.025)
        precondition(abs(contact[center - 32].x - 0.29039) < 0.001)
        begin()
        try render(gray, stepped, target, full, quality: 0.75)
        submit()
        let reduced = read(target)
        precondition(reduced[center + 3] == reduced[center + 32])
        begin()
        try render(bright, flat, target, full, limit: .nan, cinematic: true)
        submit()
        let safe = read(target)[0]
        begin()
        try render(bright, flat, target, full, limit: 1)
        submit()
        let standard = read(target)[0]
        precondition(safe.x <= 1 && safe.x > 0.9 && safe.y < standard.y)
        print(device.name, "Metal finish GPU checks passed")

        if CommandLine.arguments.contains("--benchmark") {
            let width = 1170, height = 2532
            func ramp(_ w: Int, _ h: Int) -> any MTLTexture {
                color(w, h, (0..<(w * h)).map {
                    let value = Float16($0 % 256) / 160
                    return Pixel(value, value * 0.5, 0.3, 1)
                })
            }
            let output = color(width, height)
            func measure(_ mode: String, _ w: Int, _ h: Int, enhanced: [any MTLTexture]? = nil) throws {
                let input = ramp(w, h)
                let z = depth(w, h, Array(repeating: 0.98, count: w * h))
                let rows = Int32(h / 2)
                let layout = [Region(0, rows, 1170, 1266), Region(rows, rows, 1170, 1266)]
                var samples = [Double]()
                for i in 0..<400 {
                    begin()
                    try render(input, z, output, layout, slot: i % 3, enhanced: enhanced, limit: 3, cinematic: true)
                    samples.append(submit())
                }
                let start = samples.prefix(100).sorted()
                let sustained = samples.suffix(300).sorted()
                precondition(start[0] > 0 && sustained[0] > 0)
                print("1170x2532 Duo cinematic GPU ms", mode, "first 100 p50", start[49], "p95", start[94],
                      "next 300 p50", sustained[149], "p95", sustained[284])
            }
            try measure("native", width, height)
            try measure("enhanced", 780, 1688, enhanced: [ramp(width, height / 2), ramp(width, height / 2)])
            try measure("restore", 780, 1688)
        }
        withExtendedLifetime((finish, allocator, residency)) {}
    }
}
