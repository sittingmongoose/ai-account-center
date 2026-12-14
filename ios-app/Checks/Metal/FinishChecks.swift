import Metal
import simd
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
                    quality: Float = 1, jitter: SIMD2<Float> = .zero, bend: simd_float4x4? = nil, volume: Bool = false,
                    outgoing: MetalFinish.Exposure? = nil, remaining: Float = 0, defocus: Float = 0) throws {
            for texture in [source, z, target] + (enhanced ?? []) { residency.addAllocation(texture) }
            try finish.encode(commandBuffer: command, residency: residency, slot: slot, source: source,
                              depth: z, regions: regions, enhanced: enhanced, destination: target,
                              limit: limit, cinematic: cinematic, effects: effects, quality: quality, jitter: jitter, bend: bend, volume: volume,
                              outgoing: outgoing, remaining: remaining, defocus: defocus)
        }

        let side = 96
        let size = side * side
        let full = [Region(0, 96, 96, 96)]
        let flat = depth(side, side, Array(repeating: 0.98, count: size))
        let target = color(side, side)
        let bright = color(side, side, Array(repeating: Pixel(12, 3, 1, 1), count: size))
        let targets = [target, color(side, side), color(side, side)]
        do {
            let panes = [Region(0, 46, 96, 46), Region(50, 46, 96, 46)]
            let prior = color(64, 64, (0..<4096).map { i in
                i < 2048 ? Pixel(0.4, 0, 0, 1) : Pixel(0, 0, 0.4, 1)
            })
            let film = MetalFinish.Exposure(image: prior, regions: [Region(0,32,96,46), Region(32,32,96,46)], outputHeight: side)
            precondition(film.matches(panes, height: side))
            precondition(!film.matches(full, height: side))
            precondition(!film.matches(panes, height: side + 1))
            let green = color(side, side, Array(repeating: Pixel(0, 0.4, 0, 1), count: size))
            begin()
            for slot in targets.indices {
                try render(green, flat, targets[slot], panes, slot: slot, effects: false,
                           outgoing: slot == 2 ? nil : film, remaining: [1, 0.5, 0][slot])
            }
            submit()
            let frames = targets.map(read)
            for i in 0..<size {
                let y = i / side
                if y >= 46 && y < 50 {
                    for frame in frames { precondition(frame[i] == .zero) }
                } else {
                    let channel = y < 46 ? 0 : 2
                    for frame in frames { precondition(frame[i][2 - channel] == 0 && frame[i].w == 1) }
                    precondition(frames[0][i][channel] > 0 && frames[0][i].y == 0)
                    precondition(frames[2][i][channel] == 0 && frames[2][i].y > 0)
                }
            }
            let high = frames[1][24*side+48]
            let low = frames[1][72*side+48]
            precondition(high.y > low.y && high.x > 0 && low.y > 0)
            print("Dissolve kept both panes separate across a resolution change and released the old colors")
            begin()
            try render(green, flat, targets[0], panes, slot: 0, effects: false, outgoing: film, remaining: 0.55, defocus: 1)
            submit()
            let mix = try finish.capture(slot: 0, regions: panes, height: side)
            begin()
            try render(bright, flat, targets[1], panes, slot: 0, effects: false, outgoing: mix, remaining: 1)
            try render(bright, flat, targets[2], panes, slot: 2, effects: false, outgoing: mix, remaining: 1)
            submit()
            let redirected = targets.map(read)
            for y in 0..<side {
                for x in 0..<side {
                    let i = y * side + x
                    precondition(redirected[1][i] == redirected[0][i] && redirected[2][i] == redirected[0][i])
                    if y < 46 || y >= 50 {
                        precondition(redirected[0][i][y < 46 ? 2 : 0] == 0)
                    }
                }
            }
            precondition(redirected[1][24*side+48].y > 0 && redirected[1][72*side+48].y > 0)
            print("A mid-reveal redirect kept both mixed light fields pixel-exact through slot reuse")
        }
        do {
            let stripes = color(side, side, (0..<size).map { i in
                Pixel(i % 2 == 0 ? 0.38 : 0.02, 0, 0, 1)
            })
            let other = color(side, side, (0..<size).map { i in
                Pixel(0, i / side % 2 == 0 ? 0.38 : 0.02, 0, 1)
            })
            let film = MetalFinish.Exposure(image: stripes, regions: full, outputHeight: side)
            begin()
            try render(stripes, flat, targets[0], full, slot: 0, defocus: 1)
            try render(other, flat, targets[1], full, slot: 1, outgoing: film, remaining: 1)
            try render(other, flat, targets[2], full, slot: 2, outgoing: film, remaining: 0.5)
            submit()
            let images = targets.map(read)
            for y in 6..<(side-6) {
                for x in 6..<(side-6) {
                    let i = y * side + x
                    precondition(images[0][i] == images[1][i])
                    precondition(images[1][i].x > 0.13 && images[1][i].y == 0)
                    precondition(abs(images[2][i].x - images[2][i+1].x) < 0.015)
                    precondition(images[2][i].x + images[2][i].y > 0.06)
                    precondition(images[2][i].w == 1)
                }
            }
            print("The live exit met the retained light exactly without carrying sharp outgoing stripes into the next world")
        }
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

        let bent = simd_float4x4(columns: (
            SIMD4(7.1, 3.61, 79, 0.17), SIMD4(0.26, 85, 287, 1),
            SIMD4(7.1, 3.61, 79, -0.3), SIMD4(0.26, 198, 224, -1)
        ))
        for live in [false, true] {
            begin()
            try render(panels, flat, duo, regions, effects: live, bend: bent)
            submit()
            for (i,pixel) in read(duo).enumerated() {
                if i / 143 < 49 {
                    precondition(pixel.x > 0.8 && pixel.y == pixel.z && pixel.w == 1)
                } else {
                    precondition(pixel == .zero)
                }
            }
        }

        let calibratedPanes = [Region(0, 48, 96, 48), Region(48, 48, 96, 48)]
        let ramp = color(side, side, (0..<size).map { Pixel(0, 0, 0, Float16((Double($0 % side) + 0.5) / 96)) })
        for lateral in [-1.62, 1.62] as [Float] {
            let dual = simd_float4x4(columns: (
                SIMD4(5.16, 3.1, 78.86, -0.68), SIMD4(lateral, 211, 312, 1),
                SIMD4(5.16, 3.1, 78.86, -0.34), SIMD4(lateral, 223, 314, -1)
            ))
            begin()
            try render(ramp, flat, target, calibratedPanes, effects: false, bend: dual)
            submit()
            let pixels = read(target)
            for row in [0, 46, 47, 48, 49, 95] {
                let pane = row < 48 ? 0 : 1
                let distance = dual[pane * 2 + 1].z
                let along = abs(Float(row) - 47.5) * 78.86 / 48
                let height = 5.16 * (1 - cos(max(0, 3.1 - along) / 5.16))
                let sag: Float = 5.16 * (1 - cos(Float(3.1 / 5.16)))
                let span = 1 + (1 + abs(lateral)) * sag / (distance - sag)
                for column in [0, 16, 48, 83, 95] {
                    let x = (Float(column) + 0.5) / 48 - 1
                    let u = (x + (x - lateral) * height / (distance - height)) / span
                    let expected = (1 + u) * 0.5
                    precondition(abs(Float(pixels[row * side + column].w) - expected) < 0.0008)
                }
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

        let flecks = color(side, side, (0..<size).map { i in
            let column = i % side
            if column < 8 || column >= side - 8 { return .zero }
            let sun: Float16 = column.isMultiple(of: 7) ? 24 : 0.006
            return i / side < 48 ? Pixel(sun, 0, 0, 0.25) : Pixel(0, 0, sun, 0.75)
        })
        begin()
        try render(flecks, flat, wall, [Region(0, 48, 192, 96), Region(48, 48, 192, 96)],
                   limit: 4, cinematic: true, effects: false, quality: 0.6)
        submit()
        let details = read(wall)
        for (i, pixel) in details.enumerated() {
            let column = i % 192
            let top = i / 192 < 96
            let primary = top ? pixel.x : pixel.z
            let secondary = top ? pixel.z : pixel.x
            precondition(primary.isFinite && primary >= pixel.y && primary <= pixel.w * 4)
            precondition(pixel.y >= 0 && secondary == pixel.y)
            if column < 12 || column >= 180 { precondition(pixel == .zero) }
            if (20..<172).contains(column) { precondition(pixel.w == (top ? 0.25 : 0.75)) }
        }
        precondition(details[70].x > 0.8 && details[191 * 192 + 70].z > 2.4)

        let gray = color(side, side, Array(repeating: Pixel(0.3, 0.3, 0.3, 1), count: size))
        let cloud = color(side, side, Array(repeating: Pixel(0.3, 0.3, 0.3, 1.99), count: size))
        let stepped = depth(side, side, (0..<size).map { $0 % side < 48 ? 0.979 : 0.98 })
        begin()
        try render(gray, stepped, target, full)
        submit()
        let contact = read(target)
        precondition(contact[center + 3].x < contact[center + 32].x - 0.025)
        precondition(abs(contact[center - 32].x - 0.29039) < 0.001)
        begin()
        try render(cloud, stepped, target, full)
        submit()
        precondition(read(target) == contact)
        begin()
        try render(cloud, stepped, target, full, volume: true)
        submit()
        let obscured = read(target)
        precondition(obscured[center + 3] == obscured[center + 32])
        precondition(obscured[center + 3].w == 1 && obscured[center + 3] == contact[center + 32])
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
