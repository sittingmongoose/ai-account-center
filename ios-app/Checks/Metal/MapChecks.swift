import Foundation
import ImageIO
import Metal

@main
struct MapChecks {
    static func description(
        _ source: String, channels: Int = 4, srgb: Bool = false, flip: Bool = false,
        mips: Bool = true, linear: Bool = true, wrap: Int = 1, anisotropy: Int = 2
    ) -> String {
        """
        {\(source),"channels":\(channels),"srgb":\(srgb),"flip":\(flip),"mips":\(mips),
         "linear":\(linear),"repeatX":\(wrap & 1 != 0),"repeatY":\(wrap & 2 != 0),
         "repeatZ":\(wrap & 4 != 0),"anisotropy":\(anisotropy)}
        """
    }

    static func read(_ texture: any MTLTexture, _ channels: Int, level: Int = 0) -> [UInt8] {
        let width = max(1, texture.width >> level), height = max(1, texture.height >> level)
        let depth = max(1, texture.depth >> level), row = width * channels
        var pixels = [UInt8](repeating: 0, count: row * height * depth)
        pixels.withUnsafeMutableBytes {
            texture.getBytes($0.baseAddress!, bytesPerRow: row, bytesPerImage: texture.textureType == .type3D ? row * height : 0,
                             from: MTLRegionMake3D(0, 0, 0, width, height, depth), mipmapLevel: level, slice: 0)
        }
        return pixels
    }

    static func checkImage(_ texture: any MTLTexture, file: URL, channels: Int, flip: Bool) {
        let source = CGImageSourceCreateWithURL(file as CFURL, nil)!
        let image = CGImageSourceCreateImageAtIndex(source, 0, nil)!
        let data = image.dataProvider!.data!
        precondition(image.bitsPerPixel == 32 && image.alphaInfo == .noneSkipLast)
        precondition(texture.width == image.width && texture.height == image.height)
        precondition(texture.textureType == .type2D && texture.depth == 1)
        let pixels = read(texture, channels)
        let original = CFDataGetBytePtr(data)!
        for y in 0..<image.height {
            let sourceRow = (flip ? image.height - 1 - y : y) * image.bytesPerRow
            for x in [0, image.width / 2, image.width - 1] {
                let offset = (y * image.width + x) * channels
                for c in 0..<channels {
                    let expected = c == 3 ? 255 : original[sourceRow + x * 4 + c]
                    precondition(pixels[offset + c] == expected, "Wrong pixel in \(file.lastPathComponent) at \(x),\(y),\(c)")
                }
            }
        }
    }

    static func main() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeMTL4CommandQueue()
        else { fatalError("Metal 4 hardware required") }
        let folder = URL(fileURLWithPath: CommandLine.arguments.dropFirst().first ?? "web-dashboard/hologram/worlds/maps",
                         isDirectory: true)
        let maps = try MetalMaps(device: device, resources: folder)
        let files = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "webp" }
        precondition(files.count == 26)
        var atlas: [any MTLTexture] = []
        for file in files {
            try autoreleasepool {
                let name = file.deletingPathExtension().lastPathComponent
                let srgb = ["asphalt", "metropolitan", "polar", "supercell", "sealine", "violet"].contains(name)
                let spec = description("\"name\":\"\(name)\"", srgb: srgb, flip: true)
                let (texture, _) = try maps.make(spec, bytes: nil)
                precondition(texture.pixelFormat == (srgb ? .rgba8Unorm_srgb : .rgba8Unorm))
                precondition(texture.mipmapLevelCount == 1 + Int(log2(Double(max(texture.width, texture.height)))))
                checkImage(texture, file: file, channels: 4, flip: true)
                atlas.append(texture)
            }
        }
        let storm = #""name":"storm""#
        for channels in [1, 2, 4] {
            let (image, _) = try maps.make(description(storm, channels: channels, mips: false), bytes: nil)
            checkImage(image, file: folder.appendingPathComponent("storm.webp"), channels: channels, flip: false)
            precondition(image.mipmapLevelCount == 1)
        }

        let volume = #""width":4,"height":4,"depth":4"#
        var field = Data()
        for i in UInt8(0)..<64 {
            field.append(i * 2)
            field.append(255 - i * 2)
        }
        let (noise, _) = try maps.make(description(volume, channels: 2, flip: true, wrap: 7), bytes: field)
        precondition(noise.textureType == .type3D && noise.pixelFormat == .rg8Unorm)
        precondition(noise.width == 4 && noise.height == 4 && noise.depth == 4 && noise.mipmapLevelCount == 3)
        let values = read(noise, 2)
        for z in 0..<4 {
            for y in 0..<4 {
                let source = z * 32 + (3 - y) * 8
                let target = z * 32 + y * 8
                precondition(values[target..<(target + 8)].elementsEqual(field[source..<(source + 8)]))
            }
        }
        let red = Data(0..<15)
        let flat = #""width":3,"height":5"#
        let (single, _) = try maps.make(description(flat, channels: 1, flip: true, mips: false), bytes: red)
        precondition(single.pixelFormat == .r8Unorm && read(single, 1) == [12, 13, 14, 9, 10, 11, 6, 7, 8, 3, 4, 5, 0, 1, 2])
        let layers = #""width":3,"height":1,"depth":5"#
        let (stack, _) = try maps.make(description(layers, channels: 1, srgb: true), bytes: red)
        precondition(stack.textureType == .type3D && stack.pixelFormat == .r8Unorm_srgb)
        precondition(stack.mipmapLevelCount == 3 && read(stack, 1) == Array(red))
        let (rg, _) = try maps.make(description(volume, channels: 2, srgb: true, mips: false), bytes: field)
        precondition(rg.pixelFormat == .rg8Unorm_srgb && read(rg, 2) == Array(field))

        let pair = #""width":2,"height":1"#
        let raw = Data([0, 255, 0, 0, 255, 0, 0, 16])
        let (color, sampler) = try maps.make(description(pair, srgb: true), bytes: raw)
        precondition(color.pixelFormat == .rgba8Unorm_srgb && read(color, 4) == Array(raw))
        let pixel = #""width":1,"height":1"#
        func state(_ spec: String) throws -> any MTLSamplerState {
            let (texture, state) = try maps.make(spec, bytes: raw.prefix(4))
            precondition(texture.mipmapLevelCount == 1)
            return state
        }
        let cached = try state(description(pixel))
        precondition(cached === sampler)
        for spec in [description(pixel, wrap: 0), description(pixel, wrap: 3), description(pixel, wrap: 5),
                     description(pixel, linear: false), description(pixel, mips: false), description(pixel, anisotropy: 4)] {
            let other = try state(spec)
            precondition(other !== sampler)
        }
        weak var dropped: (any MTLTexture)?
        try autoreleasepool {
            let (temporary, _) = try maps.make(description(pair), bytes: raw)
            dropped = temporary
        }
        precondition(dropped == nil)

        func generate(_ expected: [any MTLTexture]) throws {
            let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
            let allocator = device.makeCommandAllocator()!
            let command = device.makeCommandBuffer()!
            command.beginCommandBuffer(allocator: allocator)
            try maps.generate(commandBuffer: command, residency: residency)
            residency.commit()
            precondition(residency.allocationCount == expected.count)
            for texture in expected { precondition(residency.containsAllocation(texture)) }
            command.useResidencySet(residency)
            command.endCommandBuffer()
            let event = device.makeSharedEvent()!
            queue.commit([command])
            queue.signalEvent(event, value: 1)
            withExtendedLifetime((allocator, residency, command, expected)) {
                precondition(event.wait(untilSignaledValue: 1, timeoutMS: 10_000))
            }
        }
        try generate(atlas + [noise, color, stack])
        for (file, texture) in zip(files, atlas) {
            checkImage(texture, file: file, channels: 4, flip: true)
            precondition(read(texture, 4, level: texture.mipmapLevelCount - 1)[3] == 255)
        }
        let average = read(noise, 2, level: 2)
        precondition(abs(Int(average[0]) - 63) <= 1 && abs(Int(average[1]) - 192) <= 1)
        let blend = read(color, 4, level: 1)
        precondition(abs(Int(blend[0]) - 188) <= 1 && abs(Int(blend[1]) - 188) <= 1 && blend[2] == 0 && blend[3] == 8)
        try generate([])
        let (second, _) = try maps.make(description(pair), bytes: raw)
        try generate([second])
        precondition(read(second, 4, level: 1) == [128, 128, 0, 8])

        func reject(_ spec: String, _ bytes: Data? = nil) {
            do {
                _ = try maps.make(spec, bytes: bytes)
                fatalError("Accepted malformed input \(spec)")
            } catch {}
        }
        reject(description(storm), raw)
        reject(description(storm + #","width":1"#))
        reject(description(storm + #","depth":2"#))
        reject(description(#""name":"../maps/storm""#))
        reject(description(pair))
        reject(description(pair), raw.dropLast())
        reject(description(pair, channels: 3), raw.prefix(6))
        reject(description(pair + #","depth":0"#), Data())
        reject(description(#""width":9223372036854775807,"height":2"#), raw)
        print(device.name, "passed", files.count, "WebP maps, 3D field, mipmaps, sampler reuse and invalid inputs")
    }
}
