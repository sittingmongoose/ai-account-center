import CoreGraphics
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
                    quality: Float = 1, jitter: SIMD2<Float> = .zero, bend: simd_float4x4? = nil, joined: Bool = false,
                    volume: Bool = false, outgoing: MetalFinish.Exposure? = nil, remaining: Float = 0, defocus: Float = 0,
                    costumes: [MetalFinish.Costume]? = nil) throws {
            for texture in [source, z, target] + (enhanced ?? []) { residency.addAllocation(texture) }
            try finish.encode(commandBuffer: command, residency: residency, slot: slot, source: source,
                              depth: z, regions: regions, enhanced: enhanced, destination: target,
                              limit: limit, cinematic: cinematic, effects: effects, quality: quality, jitter: jitter, bend: bend,
                              joined: joined, volume: volume,
                              outgoing: outgoing, remaining: remaining, defocus: defocus, costumes: costumes)
        }

        let side = 96
        let glowReach = 25, visibleGlowReach = 16
        let opaqueBlack = Pixel(0, 0, 0, 1)
        func backed<T>(_ backdrop: SIMD3<Float>, _ body: () throws -> T) rethrows -> T {
            finish.backdrop = backdrop
            defer { finish.backdrop = .zero }
            return try body()
        }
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
                    for frame in frames { precondition(frame[i] == opaqueBlack) }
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
                precondition(pixel == opaqueBlack)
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
                    precondition(pixel == opaqueBlack)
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
            let pixels = try backed(SIMD3(1, 1, 1)) {
                begin()
                try render(ramp, flat, target, calibratedPanes, effects: false, bend: dual)
                submit()
                return read(target)
            }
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
                    let pixel = pixels[row * side + column]
                    precondition(pixel.w == 1 && pixel.x == pixel.y && pixel.y == pixel.z)
                    precondition(abs(1 - Float(pixel.x) - expected) < 0.0008)
                }
            }
        }

        let coverage = color(side, side, (0..<size).map {
            Pixel(4, 0, 0, $0 / side < 38 ? 0.25 : 0.5)
        })
        let scaled = [color(143, 49, Array(repeating: Pixel(0, 0.1, 0, 1), count: 143 * 49)),
                      color(143, 77, Array(repeating: Pixel(0, 0, 0.25, 1), count: 143 * 77))]
        let veiled = try [SIMD3<Float>.zero, SIMD3(1, 1, 1)].map { backdrop in
            try backed(backdrop) {
                begin()
                try render(coverage, flat, duo, regions, enhanced: scaled, jitter: SIMD2(0.25, 0.5))
                submit()
                return read(duo)
            }
        }
        let covered = veiled[0], lifted = veiled[1]
        for (i, pixel) in covered.enumerated() {
            let row = i / 143
            let over = lifted[i]
            precondition(pixel.w == 1 && over.w == 1)
            if row < 49 {
                precondition(pixel.x == 0 && pixel.y > 0.09 && pixel.z == 0)
                precondition(abs(1 - (Float(over.y) - Float(pixel.y)) - 0.25) < 0.001)
            } else if row >= 54 {
                precondition(pixel.x == 0 && pixel.y == 0 && pixel.z > 0.23)
                precondition(abs(1 - (Float(over.z) - Float(pixel.z)) - 0.5) < 0.001)
            } else {
                precondition(pixel == opaqueBlack && over == Pixel(1, 1, 1, 1))
            }
        }

        let black = color(side, side, Array(repeating: Pixel(0, 0, 0, 1), count: size))
        let edge = color(side, side, (0..<size).map { $0 % side < 48 ? .zero : Pixel(0, 0, 0, 1) })
        let shifted = try backed(SIMD3(1, 1, 1)) {
            begin()
            try render(edge, flat, target, full, enhanced: [black], cinematic: true,
                       effects: false, jitter: SIMD2(0.25, 0))
            submit()
            return read(target)
        }
        precondition(shifted[46] == Pixel(1, 1, 1, 1) && abs(1 - Float(shifted[47].x) - 0.25) < 0.001 && shifted[48] == opaqueBlack)

        let spot = color(side, side, (0..<size).map {
            abs($0 % side - 48) < 6 && abs($0 / side - 48) < 6 ? Pixel(5, 2, 1, 1) : .zero
        })
        let glows = try [SIMD3<Float>.zero, SIMD3(1, 1, 1)].map { backdrop in
            try backed(backdrop) {
                begin()
                try render(spot, flat, target, full, limit: 3)
                submit()
                return read(target)
            }
        }
        let glow = glows[0], glowLifted = glows[1]
        let center = 48 * side + 48
        precondition(glow[center].x > 1 && glow[center + 8].x > glow[center + 20].x)
        precondition(glow[center + 20].x > 0 && Float(glowLifted[center + 20].z) - Float(glow[center + 20].z) < 0.999)
        precondition(glow[0] == opaqueBlack && glowLifted[0] == Pixel(1, 1, 1, 1) && glow[center + 20].w == 1)
        begin()
        try render(spot, flat, target, full, effects: false)
        submit()
        let bare = read(target)
        precondition(bare[center].x <= 1 && bare[center + 8] == opaqueBlack)

        do {
            let width = 384, count = width * width
            let deep = depth(width, width, Array(repeating: 0.98, count: count))
            let seen = color(width, width)
            let whole = [Region(0, Int32(width), Int32(width), Int32(width))]
            for quality in [1, 0.6] as [Float] {
                let divisor = MetalFinish.needsDepth(effects: true, quality: quality) ? 3 : 4
                let spills = try (0..<36).map { place -> Float in
                    let left = 168 + place % 6 * divisor, top = 168 + place / 6 * divisor, lamp = 2 * divisor
                    func covers(_ i: Int) -> Bool {
                        (left..<(left + lamp)).contains(i % width) && (top..<(top + lamp)).contains(i / width)
                    }
                    let picture = color(width, width, (0..<count).map { covers($0) ? Pixel(5, 2, 1, 1) : opaqueBlack })
                    begin()
                    try render(picture, deep, seen, whole, limit: 3, quality: quality)
                    submit()
                    return read(seen).enumerated().reduce(Float(0)) { covers($1.offset) ? $0 : $0 + Float($1.element.x) }
                }
                let least = spills.min()!, most = spills.max()!
                print("A small lamp spills between \(least) and \(most) as it crosses one wide-glow pixel, quality \(quality)")
                precondition(least > 0 && most < least * 1.1, "a small lamp's glow pulses \(most / least) times as it moves")
            }
        }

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
        let raised = try backed(SIMD3(1, 1, 1)) {
            begin()
            try render(flecks, flat, wall, [Region(0, 48, 192, 96), Region(48, 48, 192, 96)],
                       limit: 4, cinematic: true, effects: false, quality: 0.6)
            submit()
            return read(wall)
        }
        for (i, pixel) in details.enumerated() {
            let column = i % 192
            let top = i / 192 < 96
            let primary = top ? pixel.x : pixel.z
            let secondary = top ? pixel.z : pixel.x
            let reach = 1 - (Float(raised[i].y) - Float(pixel.y))
            precondition(pixel.w == 1 && raised[i].w == 1)
            precondition(primary.isFinite && primary >= pixel.y && Float(primary) <= reach * 4 + 0.01)
            precondition(pixel.y >= 0 && secondary == pixel.y)
            if column < 12 || column >= 180 { precondition(pixel == opaqueBlack && raised[i] == Pixel(1, 1, 1, 1)) }
            if (20..<172).contains(column) { precondition(abs(reach - (top ? 0.25 : 0.75)) < 0.002) }
        }
        precondition(details[70].x > 0.8 && details[191 * 192 + 70].z > 2.4)

        let fold = try LandscapeFrame(width: 1878, height: 2670, ratio: 0.6, hinge: 0.5)
        let parted = try LandscapeFrame(width: 1878, height: 2670, ratio: 0.6, hinge: 0.5, gap: 0.01)
        let single = try LandscapeFrame(width: 1878, height: 2670, ratio: 0.6)
        precondition(fold.joined && !parted.joined && !single.joined)
        let halves = [Region(0, 48, 192, 96), Region(48, 48, 192, 96)]
        let horizon = color(side, side, (0..<size).map { $0 / side < 48 ? Pixel(0.1, 0.1, 0.1, 1) : Pixel(0.5, 0.5, 0.5, 1) })
        begin()
        for invalid in [[Region(0, 46, 192, 96), Region(50, 46, 192, 96)], [Region(0, 48, 192, 95), Region(48, 48, 192, 96)], full,
                        [Region(0, 48, 192, 96), Region(48, 48, 100, 96)], [Region(Int32.max, 1, 96, 48), Region(0, 48, 96, 48)]] {
            precondition((try? render(horizon, flat, wall, invalid, joined: true)) == nil)
        }
        precondition((try? render(horizon, flat, wall, [Region(Int32.max, 1, 96, 48), Region(0, 48, 96, 48)])) == nil)
        try render(horizon, flat, wall, [Region(0, 48, 192, 96), Region(48, 48, 100, 96)])
        submit()
        let picture = color(192, 192)
        begin()
        try render(horizon, flat, picture, [Region(0, 96, 192, 192)], effects: false)
        try render(horizon, flat, wall, halves, slot: 1, effects: false, joined: true)
        submit()
        let whole = read(picture), folded = read(wall)
        for i in whole.indices { precondition(abs(folded[i].x - whole[i].x) < 0.001 && folded[i].w == 1) }
        precondition(folded[95 * 192].x > folded[0].x + 0.05 && folded[96 * 192].x < folded[191 * 192].x - 0.05)
        begin()
        try render(horizon, flat, wall, halves, effects: false)
        submit()
        let apart = read(wall)
        for (i, pixel) in apart.enumerated() { precondition(pixel == apart[i / 192 < 96 ? 0 : 191 * 192]) }

        func sloped(_ row: Int) -> Pixel {
            let alpha = Float16(min(0.7, max(0.1, 0.4 + (Double(row) - 47.5) / 24)))
            return Pixel(alpha / 4, alpha / 4, alpha / 4, alpha)
        }
        let rising = color(side, side, (0..<size).map { sloped($0 / side) })
        let dimFloor = color(side, side, (0..<size).map { sloped($0 / side < 48 ? $0 / side : 0) })
        let brightWall = color(side, side, (0..<size).map { sloped($0 / side < 48 ? 95 : $0 / side) })
        let even = color(side, side, Array(repeating: Pixel(0.25, 0.25, 0.25, 1), count: size))
        func curled(_ length: Float) -> simd_float4x4 {
            let angle = length / 5.16
            let rise = 5.16 * (1 - cos(angle)), reach = 5.16 * (angle - sin(angle))
            let apex = reach + rise / (312 - rise) * (reach + 211)
            return simd_float4x4(columns: (
                SIMD4(5.16, length, 78.86, apex), SIMD4(0, -211, 312, 1),
                SIMD4(5.16, length, 78.86, apex), SIMD4(0, -211, 312, -1)
            ))
        }
        let magnified = curled(3.1)
        let paths: [(target: any MTLTexture, regions: [Region], effects: Bool, cinematic: Bool, quality: Float, limit: Float)] = [
            (target, [Region(0, 48, 96, 48), Region(48, 48, 96, 48)], true, false, 1, 1),
            (target, [Region(0, 48, 96, 48), Region(48, 48, 96, 48)], false, false, 1, 1),
            (wall, halves, true, false, 1, 1), (wall, halves, true, true, 1, 1), (wall, halves, false, false, 1, 1),
            (wall, halves, true, false, 0.6, 2), (wall, halves, true, true, 0.6, 1)
        ]
        for path in paths {
            let width = path.target.width, crease = path.target.height / 2, split = crease * width
            for joined in [false, true] {
                func shown(_ source: any MTLTexture) throws -> [Pixel] {
                    begin()
                    try render(source, flat, path.target, path.regions, limit: path.limit, cinematic: path.cinematic, effects: path.effects,
                               quality: path.quality, bend: magnified, joined: joined)
                    submit()
                    return read(path.target)
                }
                let pixels = try shown(rising), low = try shown(dimFloor), high = try shown(brightWall)
                if joined {
                    let solid = try shown(even)
                    func coverage(_ image: [Pixel], _ row: Int, _ column: Int) -> Float {
                        Float(image[row * width + column].x) / Float(solid[row * width + column].x)
                    }
                    for column in [0, width / 3, width - 1] {
                        let above = coverage(pixels, crease - 1, column), below = coverage(pixels, crease, column)
                        precondition(above < below)
                        precondition(above > coverage(low, crease - 1, column) + 0.02 && below < coverage(high, crease, column) - 0.02)
                    }
                } else {
                    precondition(pixels[..<split] == low[..<split] && pixels[split...] == high[split...])
                }
            }
        }
        print("Joined fold halves reconstruct across the crease like one picture; independent panes stay clamped")

        let curl: Float = 12 * (1 - cos(1)), roll: Float = 12 * (1 - sin(1))
        func leaning(_ lateral: Float, _ distances: SIMD2<Float>, at screen: Float) -> (bend: simd_float4x4, columns: SIMD2<Float>) {
            var columns = SIMD2<Float>()
            var arcs = [SIMD4<Float>]()
            for pane in 0..<2 {
                let distance = distances[pane], shift = curl / (distance - curl)
                arcs += [SIMD4(12, 12, 78.86, roll + shift * (roll + 211)), SIMD4(lateral, -211, distance, pane == 0 ? 1 : -1)]
                columns[pane] = (0.5 + 0.5 * (screen + (screen - lateral) * shift) / (1 + (1 + abs(lateral)) * shift)) * Float(side)
            }
            return (simd_float4x4(columns: (arcs[0], arcs[1], arcs[2], arcs[3])), columns)
        }
        let unmoved = [SIMD2<Float>(1, 0), SIMD2<Float>(1, 0)]
        for distance in [72, 150, 300] as [Float] {
            for step in -16...16 {
                precondition(MetalFinish.across(leaning(Float(step) / 10, SIMD2(distance, distance), at: 0).bend, width: side) == unmoved)
            }
        }
        for lateral in [1.4, -1.4, 0, 0.3] as [Float] {
            let maps = MetalFinish.across(leaning(lateral, SIMD2(72, 312), at: 0).bend, width: side)
            for screen in [-0.85, -0.2, 0.5, 0.85] as [Float] {
                let columns = leaning(lateral, SIMD2(72, 312), at: screen).columns
                precondition(abs(columns[0] * maps[0].x + maps[0].y - columns[1]) < 0.002)
                precondition(abs(columns[1] * maps[1].x + maps[1].y - columns[0]) < 0.002)
            }
        }
        for broken in [leaning(0.3, SIMD2(3, 312), at: 0).bend, leaning(.nan, SIMD2(72, 312), at: 0).bend] {
            precondition(MetalFinish.across(broken, width: side) == unmoved)
        }
        precondition(MetalFinish.across(nil, width: side) == unmoved)
        print("Each pane's crease column maps onto the other pane's column for the same screen point, exactly unmoved for equal panes")
        let leanPaths: [(target: any MTLTexture, regions: [Region], effects: Bool, cinematic: Bool, quality: Float)] = [
            (target, [Region(0, 48, 96, 48), Region(48, 48, 96, 48)], true, false, 1),
            (target, [Region(0, 48, 96, 48), Region(48, 48, 96, 48)], false, false, 1),
            (wall, halves, true, false, 1), (wall, halves, true, true, 1), (wall, halves, false, false, 0.6)
        ]
        for (lateral, distances) in [(Float(1.4), SIMD2<Float>(72, 312)), (Float(-1.4), SIMD2<Float>(72, 312)),
                                     (Float(0), SIMD2<Float>(312, 312))] {
            let screen: Float = lateral < 0 ? -0.85 : 0.85
            let pose = leaning(lateral, distances, at: screen)
            let stripe = color(side, side, (0..<size).map { i in
                let column = pose.columns[i / side < 48 ? 0 : 1]
                return abs(Float(i % side) + 0.5 - column) < 1.5 ? Pixel(0.308, 0.308, 0.308, 0.7) : Pixel(0.035, 0.035, 0.035, 0.7)
            })
            for path in leanPaths {
                let width = path.target.width, crease = path.target.height / 2
                let scan = screen < 0 ? 0..<(width * 52 / 192) : (width * 140 / 192)..<width
                let images = try [false, true].map { joined -> [Pixel] in
                    begin()
                    try render(stripe, flat, path.target, path.regions, cinematic: path.cinematic, effects: path.effects,
                               quality: path.quality, bend: pose.bend, joined: joined)
                    submit()
                    return read(path.target)
                }
                let inner = (crease - crease / 2)..<(crease + crease / 2)
                for pixels in images {
                    func peak(_ row: Int) -> Float { scan.map { Float(pixels[row * width + $0].x) }.max()! }
                    let nearby = min(peak(inner.lowerBound - 1), peak(inner.upperBound)), dim = Float(pixels[crease * width + width / 2].x)
                    precondition(nearby > 2 * dim)
                    for row in inner { precondition(abs(peak(row) / nearby - 1) < 0.03) }
                }
                let upper = inner.lowerBound * width, lower = inner.upperBound * width
                precondition(images[0][..<upper] == images[1][..<upper] && images[0][lower...] == images[1][lower...])
            }
        }
        print("Joined bent halves seen from a leaning eye sample the other pane at its own column for the same crease point")
        do {
            let width = 384, rows = 96, count = width * 2 * rows
            let stretch = Float(width) / Float(side)
            let regions = [Region(0, Int32(rows), Int32(width), Int32(rows)), Region(Int32(rows), Int32(rows), Int32(width), Int32(rows))]
            let deep = depth(width, 2 * rows, Array(repeating: 0.98, count: count))
            let screen = color(width, 2 * rows)
            let lean = leaning(3, SIMD2(60, 400), at: 0.2), still = leaning(0, SIMD2(312, 312), at: 0.2)
            let poses: [(bend: simd_float4x4?, columns: SIMD2<Float>)] = [
                (lean.bend, lean.columns * stretch), (still.bend, still.columns * stretch), (nil, SIMD2(repeating: 0.6 * Float(width)))
            ]
            precondition(abs(poses[0].columns[1] - poses[0].columns[0]) > 30 && abs(poses[1].columns[1] - poses[1].columns[0]) < 0.01)
            let dark = color(width, 2 * rows, Array(repeating: opaqueBlack, count: count))
            let modes: [(effects: Bool, defocus: Float, quality: Float, dissolve: Bool)] = [
                (true, 0, 1, false), (true, 0, 0.6, false), (false, 1, 1, false), (false, 0, 1, true)
            ]
            for pose in poses {
                for mode in modes {
                    for pane in 0..<2 {
                        func lit(_ owner: Int) -> any MTLTexture {
                            color(width, 2 * rows, (0..<count).map { i in
                                let row = i / width, column = Float(i % width) + 0.5
                                return (row < rows ? 0 : 1) == owner && abs(column - pose.columns[owner]) < 3 ? Pixel(4, 4, 4, 1) : opaqueBlack
                            })
                        }
                        func shown(_ source: any MTLTexture, joined: Bool) throws -> [Pixel] {
                            begin()
                            if mode.dissolve {
                                try render(dark, deep, screen, regions, effects: false, bend: pose.bend, joined: joined,
                                           outgoing: MetalFinish.Exposure(image: source, regions: regions, outputHeight: 2 * rows), remaining: 1)
                            } else {
                                try render(source, deep, screen, regions, effects: mode.effects, quality: mode.quality,
                                           bend: pose.bend, joined: joined, defocus: mode.defocus)
                            }
                            submit()
                            return read(screen)
                        }
                        let own = try shown(lit(pane), joined: false), crossing = try shown(lit(1 - pane), joined: true)
                        func balance(_ image: [Pixel], _ row: Int, _ span: ClosedRange<Int>) -> (center: Float, mass: Float) {
                            var mass: Float = 0, moment: Float = 0
                            for column in span {
                                let value = Float(image[row * width + column].x)
                                mass += value
                                moment += value * (Float(column) + 0.5)
                            }
                            return (moment / max(mass, .leastNormalMagnitude), mass)
                        }
                        var measured = 0
                        for distance in [1, 2, 3, 4, 6] {
                            let row = pane == 0 ? rows - distance : rows + distance - 1
                            let anchor = balance(own, row, 0...(width - 1))
                            precondition(anchor.mass > 1, "no own light at row \(row) pane \(pane) columns \(pose.columns) mode \(mode)")
                            let middle = Int(anchor.center.rounded())
                            let shared = balance(crossing, row, max(0, middle - 48)...min(width - 1, middle + 48))
                            if shared.mass < 0.2 { continue }
                            measured += 1
                            precondition(abs(shared.center - anchor.center) < 3,
                                         "crossing \(shared.center) own \(anchor.center) row \(row) pane \(pane) at \(pose.columns) \(mode)")
                        }
                        precondition(measured >= 3, "\(measured) crossing rows pane \(pane) columns \(pose.columns) mode \(mode)")
                    }
                }
            }
        }
        print("Joined halves seen from a leaning eye carry glare, defocus veil and a dissolving old picture across the crease",
              "to the other pane's own column for the same point")
        do {
            let width = 384, rows = 96, count = width * 2 * rows
            let stretch = Float(width) / Float(side)
            let regions = [Region(0, Int32(rows), Int32(width), Int32(rows)), Region(Int32(rows), Int32(rows), Int32(width), Int32(rows))]
            let deep = depth(width, 2 * rows, Array(repeating: 0.98, count: count))
            let screen = color(width, 2 * rows)
            let lean = leaning(3, SIMD2(60, 400), at: 0.2), still = leaning(0, SIMD2(312, 312), at: 0.2)
            let poses: [(bend: simd_float4x4?, columns: SIMD2<Float>)] = [
                (lean.bend, lean.columns * stretch), (still.bend, still.columns * stretch),
                (magnified, SIMD2(repeating: 0.6 * Float(width))), (nil, SIMD2(repeating: 0.6 * Float(width)))
            ]
            for pose in poses {
                let pixels = (0..<count).map { i -> Pixel in
                    let owner = i / width < rows ? 0 : 1, bar = abs(Float(i % width) + 0.5 - pose.columns[owner]) < 3
                    return owner == 0 ? Pixel(bar ? 0.3 : 0.05, 0.1, 0.1, 0.6) : Pixel(bar ? 0.6 : 0.2, 0.3, 0.3, bar ? 1 : 0.5)
                }
                let picture = color(width, 2 * rows, pixels)
                let panes = (0..<2).map { pane in color(width, rows, Array(pixels[(pane * rows * width)..<((pane + 1) * rows * width)])) }
                func shown(_ enhanced: [any MTLTexture]?) throws -> [Pixel] {
                    begin()
                    try render(picture, deep, screen, regions, enhanced: enhanced, effects: false, bend: pose.bend, joined: true)
                    submit()
                    return read(screen)
                }
                let plain = try shown(nil), upscaled = try shown(panes)
                for i in plain.indices {
                    precondition(abs(Float(upscaled[i].x) - Float(plain[i].x)) < 0.004 && abs(Float(upscaled[i].y) - Float(plain[i].y)) < 0.004,
                                 "enhanced \(upscaled[i]) plain \(plain[i]) at row \(i / width) column \(i % width) columns \(pose.columns)")
                }
            }
        }
        print("Joined enhanced halves that equal their source panes finish like the source, also across a leaning crease")

        let flare = color(side, side, (0..<size).map { $0 / side < 48 ? Pixel(0.1, 0.1, 0.1, 1) : Pixel(3, 2.4, 1.6, 1) })
        for (quality, limit) in [(1, 1), (0.6, 1), (1, 3)] as [(Float, Float)] {
            begin()
            try render(flare, flat, picture, [Region(0, 96, 192, 192)], limit: limit, quality: quality)
            try render(flare, flat, wall, halves, slot: 1, limit: limit, quality: quality, joined: true)
            submit()
            let lit = read(picture), shared = read(wall)
            for i in lit.indices { precondition(abs(shared[i].x - lit[i].x) < 0.001) }
            precondition(shared[80 * 192 + 96].x > shared[96].x + 0.1)
            precondition(limit == 1 || shared[150 * 192 + 96].x > 1 && shared.allSatisfy { Float($0.x) <= limit })
            begin()
            try render(flare, flat, wall, halves, limit: limit, quality: quality)
            submit()
            let separate = read(wall)
            for i in 0..<(96 * 192) { precondition(separate[i] == separate[0]) }
        }
        let beacon = color(side, side, (0..<size).map { $0 / side < 52 ? Pixel(0, 0, 0, 0) : Pixel(3, 3, 3, 0) })
        let haze = color(side, side, Array(repeating: Pixel(Float16(0.5 / 1.3), Float16(0.5 / 1.3), Float16(0.5 / 1.3), 0.5), count: size))
        for path in paths where path.effects {
            let width = path.target.width, crease = path.target.height / 2
            for quality in [1, 0.6] as [Float] {
                func shown(_ source: any MTLTexture, joined: Bool) throws -> [Pixel] {
                    begin()
                    try render(source, flat, path.target, path.regions, cinematic: path.cinematic, quality: quality,
                               bend: magnified, joined: joined)
                    submit()
                    return read(path.target)
                }
                let unit = try Float(shown(haze, joined: false)[crease * width + width / 3].x) * 2
                for joined in [false, true] {
                    let pixels = try shown(beacon, joined: joined)
                    func alpha(_ row: Int, _ column: Int) -> Float { min(1, Float(pixels[row * width + column].x) / unit) }
                    for column in [0, width / 3, width - 1] {
                        let above = alpha(crease - 1, column), below = alpha(crease, column), higher = alpha(crease - 8, column)
                        if joined {
                            precondition(above > 0.45 && abs(below - above) < 0.06 && higher > 0.15)
                        } else {
                            precondition(above == 0 && higher == 0 && below > 0.9)
                        }
                    }
                }
            }
        }
        print("Joined fold halves share one glare field across the crease; independent panes keep their own")
        do {
            let uvRows = try device.makeLibrary(source: """
                #include <metal_stdlib>
                using namespace metal;
                struct FilmVertex { float4 position [[position]]; float2 uv; };
                fragment float4 bandRows(FilmVertex fragmentIn [[stage_in]]) { return float4(fragmentIn.uv, 1, 1); }
                """, options: nil)
            let compiler = try device.makeCompiler(descriptor: MTL4CompilerDescriptor())
            func stage(_ source: any MTLLibrary, _ name: String) -> MTL4LibraryFunctionDescriptor {
                let descriptor = MTL4LibraryFunctionDescriptor()
                descriptor.library = source
                descriptor.name = name
                return descriptor
            }
            func shape(_ vertex: String) throws -> any MTLRenderPipelineState {
                let descriptor = MTL4RenderPipelineDescriptor()
                descriptor.vertexFunctionDescriptor = stage(library, vertex)
                descriptor.fragmentFunctionDescriptor = stage(uvRows, "bandRows")
                descriptor.colorAttachments[0].pixelFormat = .rgba32Float
                return try compiler.makeRenderPipelineState(descriptor: descriptor, compilerTaskOptions: nil)
            }
            let filmShape = try shape("finishTriangle"), bandShape = try shape("finishTriangleBand")
            let tableDescriptor = MTL4ArgumentTableDescriptor()
            tableDescriptor.maxBufferBindCount = 1
            tableDescriptor.initializeBindings = true
            let table = try device.makeArgumentTable(descriptor: tableDescriptor)
            let folded = simd_float4x4(columns: (
                SIMD4(12, 12, 78.86, 0), SIMD4(0, -400, 70, 1),
                SIMD4(12, 12, 78.86, 0), SIMD4(0, -400, 70, -1)
            ))
            let usual = [SIMD2<Float>(4, 0), SIMD2<Float>(0, 6), SIMD2<Float>(0, 0)]
            let poses: [(bend: simd_float4x4?, levels: [SIMD2<Float>])] = [
                (nil, usual), (magnified, usual), (curled(0.3), usual), (folded, [SIMD2<Float>(1.6, 0)])
            ]
            var worst: Float = 0
            let phone = try LandscapeFrame(width: 1878, height: 2670, ratio: 1, hinge: 0.5)
            for frame in [phone, fold] {
                let width = Int(frame.regions[0].z), height = Int(frame.regions[0].w)
                precondition(frame.regions.allSatisfy { Int($0.z) == width && Int($0.w) == height })
                let surface: any MTLTexture = {
                    let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                        pixelFormat: .rgba32Float, width: width, height: height, mipmapped: false
                    )
                    descriptor.storageMode = .shared
                    descriptor.usage = .renderTarget
                    return device.makeTexture(descriptor: descriptor)!
                }()
                func shade(_ pipeline: any MTLRenderPipelineState, _ parameters: MetalFinish.Parameters, vertices: Int) -> [SIMD4<Float>] {
                    let buffer = withUnsafeBytes(of: parameters) {
                        device.makeBuffer(bytes: $0.baseAddress!, length: $0.count, options: .storageModeShared)!
                    }
                    begin()
                    residency.addAllocation(surface)
                    residency.addAllocation(buffer)
                    let pass = MTL4RenderPassDescriptor()
                    pass.colorAttachments[0].texture = surface
                    pass.colorAttachments[0].loadAction = .clear
                    pass.colorAttachments[0].clearColor = MTLClearColorMake(-1, -1, -1, -1)
                    pass.colorAttachments[0].storeAction = .store
                    let encoder = command.makeRenderCommandEncoder(descriptor: pass)!
                    encoder.setRenderPipelineState(pipeline)
                    table.setAddress(buffer.gpuAddress, index: 0)
                    encoder.setArgumentTable(table, stages: [.vertex, .fragment])
                    encoder.drawPrimitives(primitiveType: vertices == 3 ? .triangle : .triangleStrip, vertexStart: 0, vertexCount: vertices)
                    encoder.endEncoding()
                    submit()
                    var pixels = [SIMD4<Float>](repeating: .zero, count: width * height)
                    pixels.withUnsafeMutableBytes {
                        surface.getBytes($0.baseAddress!, bytesPerRow: width * MemoryLayout<SIMD4<Float>>.stride,
                                         from: MTLRegionMake2D(0, 0, width, height), mipmapLevel: 0)
                    }
                    return pixels
                }
                for pose in poses {
                    for (pane, side) in [(0, Float(1)), (1, Float(-1))] {
                        let arc = pose.bend?[pane * 2] ?? .zero
                        let region = frame.regions[pane], rows = Float(region.y), top = Float(region.x)
                        for levels in pose.levels {
                            let parameters = MetalFinish.Parameters(
                                background: .zero, inputSize: SIMD2(Float(frame.width), rows), inputY: top, cavity: 0,
                                outputSize: SIMD2(Float(width), Float(height)), outputY: 0, enhanced: 0, jitter: .zero,
                                ceiling: 1, cinematic: 0, intensity: 0, volume: 0, bend: arc,
                                viewer: pose.bend?[pane * 2 + 1] ?? .zero, dissolve: .zero, defocus: 0, captured: 0,
                                rows: .zero, across: SIMD2(1, 0), seamSide: side, pastRows: .zero, levels: levels
                            )
                            func gate(_ y: Float) -> Bool {
                                func shine(_ count: Float) -> Bool {
                                    count > 0 && (side > 0 ? y * count - (count - 0.5) : 0.5 - y * count) > 0
                                }
                                return (side > 0 ? y * rows + top >= top + rows - 1.5 : y * rows + top < top + 1.5) ||
                                    shine(levels.x) || shine(levels.y)
                            }
                            let film = shade(filmShape, parameters, vertices: arc.x == 0 ? 3 : 20)
                            let band = shade(bandShape, parameters, vertices: 38)
                            func shown(_ row: Int, _ column: Int) -> SIMD2<Float> {
                                arc.x == 0 ?
                                    SIMD2<Float>((Float(column) + 0.5) / Float(width), (Float(row) + 0.5) / Float(height)) :
                                    SIMD2<Float>(film[row * width + column].x, film[row * width + column].y)
                            }
                            var bandRows = 0, reachRows = 0
                            for row in 0..<height {
                                var banded = false
                                let up = max(row - 1, 0), down = min(row + 1, height - 1)
                                for column in 0..<width {
                                    let i = row * width + column
                                    let left = max(column - 1, 0), right = min(column + 1, width - 1)
                                    let expected = shown(row, column)
                                    let pixel = abs(shown(down, column) - shown(up, column)) / Float(down - up) +
                                        abs(shown(row, right) - shown(row, left)) / Float(right - left)
                                    let tolerance = pixel / (arc.x == 0 ? 256 : 1024)
                                    precondition(film[i].z == 1)
                                    if gate(expected.y - side * tolerance.y) {
                                        precondition(band[i].z == 1, "uncovered uv \(expected) at \(row) \(column) pane \(pane) rows \(rows)")
                                    }
                                    if band[i].z == 1 {
                                        let error = abs(SIMD2<Float>(band[i].x, band[i].y) - expected)
                                        precondition(all(error .<= tolerance),
                                                     "band \(band[i]) film \(expected) tolerance \(tolerance) at \(row) \(column) pane \(pane)")
                                        worst = max(worst, (error / max(pixel, SIMD2(repeating: .leastNormalMagnitude))).max())
                                        banded = true
                                    } else {
                                        precondition(band[i] == SIMD4<Float>(repeating: -1),
                                                     "stray band \(band[i]) row \(row) column \(column) pane \(pane) rows \(rows)")
                                    }
                                    if gate(expected.y) { reachRows = max(reachRows, side > 0 ? height - row : row + 1) }
                                }
                                bandRows += banded ? 1 : 0
                            }
                            let section = arc.x == 0 ? 0 : Int((arc.y / 8 / arc.z * Float(height)).rounded(.up)) + 1
                            let flatQuad = arc.x != 0 && Float(reachRows + 1) >= arc.y / arc.z * Float(height)
                            precondition(reachRows > 0 && bandRows <= (flatQuad ? height : 2 * reachRows + section + 3),
                                         "band rows \(bandRows) reach \(reachRows) section \(section) flat \(flatQuad) pane \(pane)")
                        }
                    }
                }
            }
            print("The crease band covers every film row the seam gate selects at the phone's pane size; on bent panes it draws the film's",
                  "own triangles, its uv within 1/1024 pixel of the film's, on flat panes within 1/256 pixel (worst \(worst) pixel)")
        }
        do {
            let rows = 202, count = 192 * 2 * rows
            let tall = color(192, 2 * rows, (0..<count).map { i in
                let row = i / 192, wave = Float16(1.2 + 1.6 * (Double(row) * 0.137).truncatingRemainder(dividingBy: 1))
                if abs(row - rows) >= 100 { return Pixel(wave, wave * 0.8, wave * 0.6, 1) }
                return row < rows ? Pixel(0.1, 0.1, 0.1, 1) : Pixel(3, 2.4, 1.6, 1)
            })
            let level = depth(192, 2 * rows, Array(repeating: 0.98, count: count))
            let strip = color(192, 2 * rows)
            let stacked = [Region(0, Int32(rows), 192, Int32(rows)), Region(Int32(rows), Int32(rows), 192, Int32(rows))]
            for quality in [1, 0.6] as [Float] {
                begin()
                try render(tall, level, strip, stacked, quality: quality)
                submit()
                let apart = read(strip)
                begin()
                try render(tall, level, strip, stacked, quality: quality, joined: true)
                submit()
                let together = read(strip)
                let divisor = MetalFinish.needsDepth(effects: true, quality: quality) ? 3 : 4
                let reach = glowReach * divisor, visible = visibleGlowReach * divisor
                for row in Array(0..<(rows - visible)) + Array((rows + visible)..<(2 * rows)) {
                    for column in 0..<192 {
                        let i = row * 192 + column
                        precondition(abs(Float(together[i].x) - Float(apart[i].x)) < 0.001)
                        precondition(row >= rows - reach && row < rows + reach || together[i] == apart[i])
                    }
                }
                precondition(together[(rows - 1) * 192 + 96].x > apart[(rows - 1) * 192 + 96].x + 0.1)
            }
        }
        print("Joined fold halves keep each pane's own light grid, so only rows near the crease change")
        do {
            let one = [Region(0, 96, 192, 192)]
            begin()
            try render(flare, flat, picture, one, slot: 2, effects: false, defocus: 1)
            try render(flare, flat, wall, halves, slot: 1, effects: false, joined: true, defocus: 1)
            submit()
            let whole = read(picture), veiled = read(wall)
            for i in whole.indices { precondition(abs(veiled[i].x - whole[i].x) < 0.002) }
            precondition(veiled[95 * 192 + 96].x > veiled[0].x + 0.1)
            let wholeHeld = try finish.capture(slot: 2, regions: one, height: 192)
            let held = try finish.capture(slot: 1, regions: halves, height: 192)
            begin()
            try render(horizon, flat, picture, one, slot: 0, effects: false, outgoing: wholeHeld, remaining: 1)
            submit()
            let wholeCarried = read(picture)
            begin()
            try render(horizon, flat, wall, halves, slot: 0, effects: false, joined: true, outgoing: held, remaining: 1)
            submit()
            let carried = read(wall)
            for i in wholeCarried.indices { precondition(abs(carried[i].x - wholeCarried[i].x) < 0.002) }
            precondition(carried[95 * 192 + 96].x > carried[0].x + 0.1)
            begin()
            try render(flare, flat, wall, halves, slot: 0, effects: false, defocus: 1)
            submit()
            let separate = read(wall)
            for i in 0..<(96 * 192) { precondition(separate[i] == separate[0]) }
        }
        print("Joined fold halves share one defocus veil across the crease, also when a dissolve carries it; independent panes keep their own")
        do {
            let unequal = [Region(0, 40, 192, 80), Region(40, 56, 192, 112)]
            let veined = color(side, side, (0..<size).map {
                let row = Float($0 / side), column = Float($0 % side)
                return Pixel(Float16(0.05 + 0.01 * row), Float16(0.3 + 0.2 * sin(column * 0.7)), Float16(row < 40 ? 0.1 : 2), 1)
            })
            begin()
            try render(veined, flat, wall, unequal, slot: 1, effects: false, joined: true, defocus: 1)
            submit()
            let shared = read(wall)
            begin()
            try render(veined, flat, wall, unequal, slot: 1, effects: false, defocus: 1)
            submit()
            let own = read(wall)
            let reach = 12
            for row in Array(0..<(80 - reach)) + Array((80 + reach)..<192) {
                for column in 0..<192 { precondition(shared[row * 192 + column] == own[row * 192 + column]) }
            }
            precondition(((80 - reach)..<(80 + reach)).contains { shared[$0 * 192 + 96] != own[$0 * 192 + 96] })
        }
        print("A joined fold's defocus veil equals independent panes bit for bit beyond the crease reach")
        do {
            let one = [Region(0, 96, 192, 192)]
            begin()
            try render(flare, flat, picture, one, slot: 2, effects: false,
                       outgoing: MetalFinish.Exposure(image: horizon, regions: one, outputHeight: 192), remaining: 1)
            try render(flare, flat, wall, halves, slot: 1, effects: false, joined: true,
                       outgoing: MetalFinish.Exposure(image: horizon, regions: halves, outputHeight: 192), remaining: 1)
            submit()
            let whole = read(picture), dissolved = read(wall)
            for i in whole.indices { precondition(abs(dissolved[i].x - whole[i].x) < 0.002) }
            precondition(dissolved[95 * 192 + 96].x > dissolved[0].x + 0.05)
            begin()
            try render(flare, flat, wall, halves, slot: 1, effects: false,
                       outgoing: MetalFinish.Exposure(image: horizon, regions: halves, outputHeight: 192), remaining: 1)
            submit()
            let apart = read(wall)
            for i in 0..<(96 * 192) { precondition(apart[i] == apart[0]) }
        }
        print("A joined fold dissolving from a joined old picture blurs it across the crease like one picture; independent panes keep their own")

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
        let linear = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!
        func linearRGB(_ color: CGColor) -> SIMD3<Float> {
            let parts = color.converted(to: linear, intent: .defaultIntent, options: nil)!.components!
            return SIMD3(Float(parts[0]), Float(parts[1]), Float(parts[2]))
        }
        let light = linearRGB(CGColor(gray: 1, alpha: 1))
        let dark = linearRGB(CGColor(srgbRed: 0.017, green: 0.031, blue: 0.052, alpha: 1))
        precondition(light == SIMD3(1, 1, 1) && abs(dark.x - 0.0013158) < 1e-6 && abs(dark.y - 0.0023994) < 1e-6 &&
                     abs(dark.z - 0.0041183) < 1e-6)
        let holed: [Pixel] = (0..<size).map {
            let row = $0 / side
            return row < 16 ? .zero : row < 32 ? Pixel(0.2, 0.1, 0.05, 0.5) : Pixel(0.3, 0.2, 0.1, 1)
        }
        let filled = Array(repeating: Pixel(0.3, 0.2, 0.1, 1), count: size)
        let holes = color(side, side, holed)
        let solid = color(side, side, filled)
        func sharpened(_ pixels: [Pixel], _ region: Region) -> any MTLTexture {
            let width = Int(region.z), height = Int(region.w)
            return color(width, height, (0..<(width * height)).map {
                pixels[(Int(region.x) + $0 / width * Int(region.y) / height) * side + $0 % width * side / width]
            })
        }
        let swept = simd_float4x4(columns: (
            SIMD4(5.16, 3.1, 78.86, -0.68), SIMD4(0.4, 211, 312, 1),
            SIMD4(5.16, 3.1, 78.86, -0.34), SIMD4(0.4, 223, 314, -1)
        ))
        let wide = [Region(0, 48, 192, 96), Region(48, 48, 192, 96)]
        let broad = color(2 * side, 2 * side)
        let crossed: [Pixel] = (0..<size).map {
            let row = $0 / side
            return row < 16 ? .zero : row < 64 ? Pixel(0.2, 0.1, 0.05, 0.5) : Pixel(0.3, 0.2, 0.1, 1)
        }
        let crossing = color(side, side, crossed)
        let layouts: [(regions: [Region], bend: simd_float4x4?, limit: Float, cinematic: Bool, quality: Float, enhanced: Bool,
                       joined: Bool, holes: any MTLTexture, holed: [Pixel])] = [
            (full, nil, 1, false, 1, false, false, holes, holed),
            ([Region(0, 46, 96, 46), Region(50, 46, 96, 46)], nil, 1, false, 1, false, false, holes, holed),
            (calibratedPanes, swept, 1, false, 1, false, false, holes, holed),
            (wide, swept, 1, true, 0.6, false, false, holes, holed),
            (wide, swept, 1, true, 1, false, false, holes, holed),
            (wide, swept, 2.6, false, 0.6, false, false, holes, holed),
            (wide, swept, 2.6, false, 1, false, false, holes, holed),
            (calibratedPanes, swept, 1, false, 0.6, true, false, holes, holed),
            (calibratedPanes, swept, 1, false, 1, true, false, holes, holed),
            (calibratedPanes, nil, 1, false, 1, false, true, crossing, crossed),
            (calibratedPanes, swept, 1, false, 1, false, true, crossing, crossed)
        ]
        for layout in layouts {
            let canvas = layout.regions.allSatisfy { Int($0.z) <= side } ? target : broad
            let width = canvas.width
            for effects in [false, true] {
                func shown(_ source: any MTLTexture, _ pixels: [Pixel], over backdrop: SIMD3<Float>) throws -> [Pixel] {
                    try backed(backdrop) {
                        let enhanced = layout.enhanced ? layout.regions.map { sharpened(pixels, $0) } : nil
                        begin()
                        try render(source, flat, canvas, layout.regions, enhanced: enhanced, limit: layout.limit, cinematic: layout.cinematic,
                                   effects: effects, quality: layout.quality, bend: layout.bend, joined: layout.joined)
                        submit()
                        return read(canvas)
                    }
                }
                let unlit = try shown(layout.holes, layout.holed, over: .zero), lit = try shown(layout.holes, layout.holed, over: light)
                let night = try shown(layout.holes, layout.holed, over: dark)
                var uncovered = 0
                for i in unlit.indices {
                    precondition(unlit[i].w == 1 && lit[i].w == 1 && night[i].w == 1)
                    let exposed = Float(lit[i].y) - Float(unlit[i].y)
                    precondition(exposed >= -0.001 && exposed <= 1.001)
                    for channel in 0..<3 {
                        let expected = Float(unlit[i][channel]) + exposed * dark[channel]
                        precondition(abs(Float(night[i][channel]) - expected) < 0.0005)
                    }
                    if unlit[i] == opaqueBlack {
                        uncovered += 1
                        precondition(lit[i] == Pixel(1, 1, 1, 1))
                        precondition(night[i] == Pixel(Float16(dark.x), Float16(dark.y), Float16(dark.z), 1))
                    }
                }
                precondition(uncovered >= width * (layout.bend == nil ? 16 : 1))
                let covered = try [SIMD3<Float>.zero, light, dark].map { try shown(solid, filled, over: $0) }
                precondition(covered.allSatisfy { $0.allSatisfy { $0.w == 1 } })
                let first = Int(layout.regions[0].w), last = Int(layout.regions[layout.regions.count - 1].w)
                let written = layout.bend == nil ? (0..<size).filter { $0 / side < first || $0 / side >= side - last }
                    : covered[0].indices.filter { covered[0][$0] == covered[1][$0] }
                let opaque = unlit.indices.filter { unlit[$0] == lit[$0] }
                precondition(!opaque.isEmpty && Set(opaque).isSubset(of: Set(written)))
                for i in written { precondition(covered[0][i] == covered[1][i] && covered[1][i] == covered[2][i]) }
            }
        }
        print("Uncovered and partly covered finish pixels show the plan background at alpha 1 in light and dark; covered pixels ignore it")
        do {
            let rows = 160, count = 192 * 2 * rows
            let banded = color(192, 2 * rows, (0..<count).map { i in
                let row = i / 192, column = Float(i % 192)
                guard abs(row - rows) < 80 else {
                    let level = Float16(0.8 + 0.6 * sin(Float(row) * 0.37 + column * 0.11))
                    return Pixel(level, level * 0.6, level * 0.4, 1)
                }
                return row < rows ? Pixel(0.1, 0.1, 0.1, 1) : Pixel(3, 2.4, 1.6, 1)
            })
            let deep = depth(192, 2 * rows, Array(repeating: 0.98, count: count))
            let tall = color(192, 2 * rows)
            let stacked = [Region(0, Int32(rows), 192, Int32(rows)), Region(Int32(rows), Int32(rows), 192, Int32(rows))]
            for quality in [1, 0.6] as [Float] {
                let shown = try [false, true].map { joined -> [Pixel] in
                    begin()
                    try render(banded, deep, tall, stacked, quality: quality, joined: joined)
                    submit()
                    return read(tall)
                }
                let divisor = MetalFinish.needsDepth(effects: true, quality: quality) ? 3 : 4
                let reach = glowReach * divisor, visible = visibleGlowReach * divisor
                let far = Array(0..<((rows - reach) * 192)) + Array(((rows + reach) * 192)..<count)
                let faint = Array(0..<((rows - visible) * 192)) + Array(((rows + visible) * 192)..<count)
                for column in [0, 96, 191] {
                    let i = (rows - 1) * 192 + column
                    precondition(Float(shown[1][i].x) > Float(shown[0][i].x) + 0.15,
                                 "gain \(shown[1][i]) apart \(shown[0][i]) column \(column) quality \(quality)")
                }
                precondition(far.allSatisfy { shown[1][$0] == shown[0][$0] }, "far field quality \(quality)")
                precondition(faint.allSatisfy { abs(Float(shown[1][$0].x) - Float(shown[0][$0].x)) < 0.001 },
                             "faint field quality \(quality)")
            }
        }
        print("A joined fold carries glare across the crease and equals independent panes bit for bit beyond the crease reach")

        do {
            let width = 384, rows = 96, count = width * 2 * rows
            let regions = [Region(0, Int32(rows), Int32(width), Int32(rows)), Region(Int32(rows), Int32(rows), Int32(width), Int32(rows))]
            let deep = depth(width, 2 * rows, Array(repeating: 0.98, count: count))
            let screen = color(width, 2 * rows)
            let dark = color(width, 2 * rows, Array(repeating: opaqueBlack, count: count))
            let lean = leaning(3, SIMD2(60, 400), at: 0.2), columns = lean.columns * (Float(width) / Float(side))
            precondition(abs(columns[1] - columns[0]) > 30)
            func lit(_ owner: Int) -> any MTLTexture {
                color(width, 2 * rows, (0..<count).map { i in
                    let row = i / width, column = Float(i % width) + 0.5
                    return (row < rows ? 0 : 1) == owner && abs(column - columns[owner]) < 3 ? Pixel(4, 4, 4, 1) : opaqueBlack
                })
            }
            func veil(_ picture: any MTLTexture, pane: Int, dissolve: Bool) throws -> (pixels: [Pixel], width: Int, row: Int) {
                begin()
                if dissolve {
                    try render(dark, deep, screen, regions, effects: false, bend: lean.bend, joined: true,
                               outgoing: MetalFinish.Exposure(image: picture, regions: regions, outputHeight: 2 * rows), remaining: 1)
                } else {
                    try render(picture, deep, screen, regions, effects: false, bend: lean.bend, joined: true, defocus: 1)
                }
                submit()
                let field = try finish.capture(slot: 0, regions: regions, height: 2 * rows).fields[pane]
                let copy = color(field.width, field.height)
                begin()
                residency.addAllocation(field)
                residency.addAllocation(copy)
                let encoder = command.makeComputeCommandEncoder()!
                encoder.copy(sourceTexture: field, destinationTexture: copy)
                encoder.endEncoding()
                submit()
                return (read(copy), field.width, pane == 0 ? field.height - 1 : 0)
            }
            for dissolve in [false, true] {
                for pane in 0..<2 {
                    let own = try veil(lit(pane), pane: pane, dissolve: dissolve)
                    let crossing = try veil(lit(1 - pane), pane: pane, dissolve: dissolve)
                    func balance(_ pixels: [Pixel]) -> (center: Float, mass: Float) {
                        var mass: Float = 0, moment: Float = 0
                        for column in 0..<own.width {
                            let value = Float(pixels[own.row * own.width + column].x)
                            mass += value
                            moment += value * (Float(column) + 0.5)
                        }
                        return (moment / max(mass, .leastNormalMagnitude), mass)
                    }
                    let anchor = balance(own.pixels), shared = balance(crossing.pixels)
                    let unmapped = columns[1 - pane] * Float(own.width) / Float(width)
                    precondition(anchor.mass > 1 && shared.mass > 0.1,
                                 "veil mass own \(anchor.mass) crossing \(shared.mass) pane \(pane) dissolve \(dissolve)")
                    precondition(abs(shared.center - anchor.center) < 1.5 && abs(unmapped - anchor.center) > 10,
                                 "veil crossing \(shared.center) own \(anchor.center) unmapped \(unmapped) pane \(pane) dissolve \(dissolve)")
                }
            }
        }
        print("A joined fold's first defocus field takes the other pane's edge row at its own column for the same crease point,",
              "also from a dissolving old picture")
        do {
            let near: Float = 1, far: Float = 100, wide: Float = 0.5
            func buffered(_ distance: Float) -> Float { (1 / near - 1 / distance) / (1 / near - 1 / far) }
            func costume(_ look: SIMD3<Float>, _ region: Region) -> MetalFinish.Costume {
                let top = Float(region.x), rows = Float(region.y)
                let frame = simd_float4x4(columns: (SIMD4(2 * wide / Float(side), 0, 0, 0), SIMD4(0, -2 * wide / rows, 0, 0),
                                                    SIMD4(0, 0, 0, 1 / far - 1 / near), SIMD4(-wide, wide * (1 + 2 * top / rows), -1, 1 / near)))
                let seen = frame.inverse
                let facing = simd_float3x3(columns: (SIMD3(seen[0].x, seen[1].x, seen[2].x), SIMD3(seen[0].y, seen[1].y, seen[2].y),
                                                     SIMD3(seen[0].w, seen[1].w, seen[2].w)))
                return MetalFinish.Costume(frame: frame, facing: facing, eye: .zero, look: SIMD4(look, 0),
                                           place: SIMD4(-10 * wide, 0, 0, rows / 2 / wide), lens: SIMD4(1, 0, 0, 0))
            }
            let box = depth(side, side, (0..<size).map { i in
                buffered((32..<64).contains(i % side) && (32..<64).contains(i / side) ? 8 : 10)
            })
            let paint = color(side, side, Array(repeating: Pixel(0.1, 0.3, 0.6, 1), count: size))
            let plainLook = SIMD3<Float>.zero, looks: [SIMD3<Float>] = [SIMD3(1, 0, 0), SIMD3(0, 1, 0), SIMD3(0, 0, 1)]
            func shot(_ regions: [Region], _ wear: [SIMD3<Float>]?, of scene: (any MTLTexture, any MTLTexture)? = nil,
                      effects: Bool = false) throws -> [Pixel] {
                begin()
                try render(scene?.0 ?? paint, scene?.1 ?? box, target, regions, cinematic: true, effects: effects,
                           costumes: wear.map { zip($0, regions).map(costume) })
                submit()
                return read(target)
            }
            func apart(_ a: Pixel, _ b: Pixel) -> Float {
                (0..<3).map { abs(Float(a[$0]) - Float(b[$0])) }.max()!
            }
            let plain = try shot(full, nil), unworn = try shot(full, [plainLook])
            precondition(zip(plain, unworn).allSatisfy { apart($0, $1) < 0.006 }, "A look of no weight changed the picture")
            let worn = try looks.map { try shot(full, [$0]) }
            for (index, image) in worn.enumerated() {
                let others = [plain] + worn.enumerated().filter { $0.offset != index }.map(\.element)
                for other in others { precondition(apart(image[48 * side + 48], other[48 * side + 48]) > 0.05, "Look \(index) is hard to tell") }
            }
            let clay = worn[0], metal = worn[1]
            for y in 0..<side {
                for x in 0..<side {
                    let inside = (40..<56).contains(x) && (40..<56).contains(y)
                    let outside = !(24..<72).contains(x) || !(24..<72).contains(y)
                    if inside { precondition(apart(clay[y * side + x], clay[48 * side + 48]) < 0.004, "A group border shows at \(x) \(y)") }
                    if outside { precondition(apart(clay[y * side + x], clay[0]) < 0.004, "A group border shows at \(x) \(y)") }
                }
            }
            let rim = metal[48 * side + 32], face = metal[48 * side + 40]
            precondition(rim.y > face.y * 1.15, "The outline of the box is missing: \(rim) against \(face)")
            let dusk = (color(side, side, Array(repeating: Pixel(1, 0.4, 0.1, 1), count: size)),
                        depth(side, side, Array(repeating: 1, count: size)))
            let sky = try shot(full, [looks[1]], of: dusk)
            precondition(apart(sky[4 * side + 48], sky[91 * side + 48]) < 0.004, "The sky below eye level is another metal than above")
            let lamp = (color(side, side, (0..<size).map { i in
                (44..<52).contains(i % side) && (44..<52).contains(i / side) ? Pixel(6, 0.4, 0.1, 1) : Pixel(0.01, 0.01, 0.01, 1)
            }), depth(side, side, Array(repeating: buffered(10), count: size)))
            let shine = try ([plainLook] + looks).map { try shot(full, [$0], of: lamp, effects: true)[48 * side + 56] }
            precondition(shine[0].y < 0.35 * shine[0].x && shine[2].y > 0.4 * shine[2].x && shine[3].z > 1.5 * shine[3].x,
                         "The light around a lamp keeps its own colour: \(shine)")
            let ridge = (paint, depth(side, side, (0..<size).map { i in
                let across = (Float(i % side) + 0.5) / Float(side) - 0.5
                return buffered(10 / (1 - 0.3 * abs(across)))
            }))
            let roof = try shot(full, [looks[0]], of: ridge)[(48 * side)..<(49 * side)].map { Float($0.y) }
            let slopes = abs(roof[84] - roof[12]), steepest = zip(roof, roof.dropFirst()).map { abs($0 - $1) }.max()!
            precondition(slopes > 0.05 && steepest < 0.2 * slopes, "A gentle ridge shows as a hard line: \(steepest) of \(slopes)")
            func marked(_ mark: Float16, _ ink: Pixel = Pixel(0.1, 0.3, 0.6, 1)) -> any MTLTexture {
                color(side, side, Array(repeating: Pixel(ink.x, ink.y, ink.z, mark), count: size))
            }
            func spread(_ image: [Pixel]) -> Float {
                let inner = (8..<(side - 8)).flatMap { y in (8..<(side - 8)).map { image[y * side + $0] } }
                return (0..<3).map { c in Float(inner.map { $0[c] }.max()! - inner.map { $0[c] }.min()!) }.max()!
            }
            for look in looks {
                let solid = try spread(shot(full, [look], of: ridge)), land = try spread(shot(full, [look], of: (marked(0.6), ridge.1)))
                precondition(solid > 0.02 && land < 0.004, "The triangles of the ground show: \(land), on a solid \(solid)")
                let edged = try spread(shot(full, [look])), airy = try spread(shot(full, [look], of: (marked(0), box)))
                precondition(edged > 0.05 && airy < 0.004, "An outline shines through the air before it: \(airy), on a solid \(edged)")
                let frame = try shot(full, [look], of: (marked(-0.8, Pixel(0, 0, 0, 1)), box)), dark = try shot(full, nil, of: (marked(1, Pixel(0, 0, 0, 1)), box))
                precondition(zip(frame, dark).allSatisfy { apart($0, $1) < 0.004 }, "The black frame around the glass takes a look")
            }
            let panes = [Region(0, 48, 96, 48), Region(48, 48, 96, 48)]
            let halves = try shot(panes, nil), upper = try shot(panes, [looks[1], plainLook]), lower = try shot(panes, [plainLook, looks[1]])
            for i in 0..<size {
                let above = i < size / 2
                precondition(apart((above ? lower : upper)[i], halves[i]) < 0.006, "A pane wears the other pane's look at \(i)")
            }
            precondition(apart(upper[20 * side + 10], halves[20 * side + 10]) > 0.05 && apart(lower[80 * side + 10], halves[80 * side + 10]) > 0.05)
            var words = [Float](repeating: 0, count: MetalFinish.costumeWords)
            func accepted(_ stride: Float) -> Bool {
                words[40] = stride
                return (try? words.withUnsafeBufferPointer { try MetalFinish.costumes($0) }) != nil
            }
            precondition(accepted(1) && accepted(2) && !accepted(3) && !accepted(0), "A look reaches past its tile")
            print("A look dresses each pane on its own, colours the light around a lamp, draws the outline of a solid, rounds a gentle ridge,",
                  "keeps the sky in one metal, shows no border between its groups, no triangle of the ground and no edge behind air,",
                  "and leaves the black frame black")
        }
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
