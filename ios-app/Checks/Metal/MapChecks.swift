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

    static func read(
        _ texture: any MTLTexture, _ channels: Int, level: Int = 0,
        device: any MTLDevice, queue: any MTL4CommandQueue
    ) throws -> [UInt8] {
        let width = max(1, texture.width >> level), height = max(1, texture.height >> level)
        let depth = max(1, texture.depth >> level), row = width * channels
        let readable: any MTLTexture
        let sourceLevel: Int
        if texture.storageMode == .private {
            let descriptor = MTLTextureDescriptor()
            descriptor.textureType = texture.textureType
            descriptor.width = width
            descriptor.height = height
            descriptor.depth = depth
            descriptor.pixelFormat = texture.pixelFormat
            descriptor.mipmapLevelCount = 1
            descriptor.storageMode = .shared
            descriptor.usage = .shaderRead
            guard let staging = device.makeTexture(descriptor: descriptor),
                  let allocator = device.makeCommandAllocator(),
                  let command = device.makeCommandBuffer(),
                  let event = device.makeSharedEvent() else { fatalError("Readback setup failed") }
            let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
            residency.addAllocation(texture)
            residency.addAllocation(staging)
            residency.commit()
            command.beginCommandBuffer(allocator: allocator)
            command.useResidencySet(residency)
            guard let encoder = command.makeComputeCommandEncoder() else { fatalError("Readback encoding failed") }
            encoder.copy(sourceTexture: texture, sourceSlice: 0, sourceLevel: level,
                         sourceOrigin: MTLOrigin(), sourceSize: MTLSize(width: width, height: height, depth: depth),
                         destinationTexture: staging, destinationSlice: 0, destinationLevel: 0,
                         destinationOrigin: MTLOrigin())
            encoder.endEncoding()
            command.endCommandBuffer()
            queue.commit([command])
            queue.signalEvent(event, value: 1)
            withExtendedLifetime((allocator, residency, command, texture, staging)) {
                precondition(event.wait(untilSignaledValue: 1, timeoutMS: 10_000))
            }
            readable = staging
            sourceLevel = 0
        } else {
            readable = texture
            sourceLevel = level
        }
        var pixels = [UInt8](repeating: 0, count: row * height * depth)
        pixels.withUnsafeMutableBytes {
            readable.getBytes($0.baseAddress!, bytesPerRow: row,
                              bytesPerImage: readable.textureType == .type3D ? row * height : 0,
                              from: MTLRegionMake3D(0, 0, 0, width, height, depth),
                              mipmapLevel: sourceLevel, slice: 0)
        }
        return pixels
    }

    static func checkImage(
        _ texture: any MTLTexture, file: URL, channels: Int, flip: Bool,
        device: any MTLDevice, queue: any MTL4CommandQueue
    ) throws {
        let source = CGImageSourceCreateWithURL(file as CFURL, nil)!
        let image = CGImageSourceCreateImageAtIndex(source, 0, nil)!
        let data = image.dataProvider!.data!
        precondition(image.bitsPerPixel == 32 && image.alphaInfo == .noneSkipLast)
        precondition(texture.width == image.width && texture.height == image.height)
        precondition(texture.textureType == .type2D && texture.depth == 1)
        let pixels = try read(texture, channels, device: device, queue: queue)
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
                precondition(texture.storageMode == .private && !MetalMaps.rowWritable(texture))
                precondition(texture.pixelFormat == (srgb ? .rgba8Unorm_srgb : .rgba8Unorm))
                precondition(texture.mipmapLevelCount == 1 + Int(log2(Double(max(texture.width, texture.height)))))
                atlas.append(texture)
            }
        }
        let storm = #""name":"storm""#
        var stormMaps: [(Int, any MTLTexture)] = []
        for channels in [1, 2, 4] {
            let (image, _) = try maps.make(description(storm, channels: channels, mips: false), bytes: nil)
            precondition(image.storageMode == .private && image.mipmapLevelCount == 1 && !MetalMaps.rowWritable(image))
            stormMaps.append((channels, image))
        }

        let volume = #""width":4,"height":4,"depth":4"#
        var field = Data()
        for i in UInt8(0)..<64 {
            field.append(i * 2)
            field.append(255 - i * 2)
        }
        let (noise, _) = try maps.make(description(volume, channels: 2, flip: true, wrap: 7), bytes: field)
        precondition(noise.storageMode == .private && noise.textureType == .type3D && noise.pixelFormat == .rg8Unorm)
        precondition(noise.width == 4 && noise.height == 4 && noise.depth == 4 && noise.mipmapLevelCount == 3)
        let red = Data(0..<15)
        let flat = #""width":3,"height":5"#
        let (single, _) = try maps.make(description(flat, channels: 1, flip: true, mips: false), bytes: red)
        precondition(single.storageMode == .private && single.pixelFormat == .r8Unorm && single.mipmapLevelCount == 1)
        let layers = #""width":3,"height":1,"depth":5"#
        let (stack, _) = try maps.make(description(layers, channels: 1, srgb: true), bytes: red)
        precondition(stack.storageMode == .private && stack.textureType == .type3D && stack.pixelFormat == .r8Unorm_srgb)
        precondition(stack.mipmapLevelCount == 3)
        let (rg, _) = try maps.make(description(volume, channels: 2, srgb: true, mips: false), bytes: field)
        precondition(rg.storageMode == .private && rg.pixelFormat == .rg8Unorm_srgb && rg.mipmapLevelCount == 1)

        let pair = #""width":2,"height":1"#
        let raw = Data([0, 255, 0, 0, 255, 0, 0, 16])
        let (color, sampler) = try maps.make(description(pair, srgb: true), bytes: raw)
        precondition(color.storageMode == .private && color.pixelFormat == .rgba8Unorm_srgb)
        let pixel = #""width":1,"height":1"#
        func state(_ spec: String) throws -> any MTLSamplerState {
            let (texture, state) = try maps.make(spec, bytes: raw.prefix(4))
            precondition(texture.storageMode == .shared && texture.mipmapLevelCount == 1)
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
            var retained = [Any]()
            command.beginCommandBuffer(allocator: allocator)
            precondition(maps.needsPreparation == !expected.isEmpty)
            try maps.generate(commandBuffer: command, residency: residency) { retained.append($0) }
            residency.commit()
            precondition(retained.count == expected.count)
            precondition(residency.allocationCount == expected.count * 2)
            for texture in expected { precondition(residency.containsAllocation(texture)) }
            command.useResidencySet(residency)
            command.endCommandBuffer()
            let event = device.makeSharedEvent()!
            queue.commit([command])
            queue.signalEvent(event, value: 1)
            withExtendedLifetime((allocator, residency, command, expected, retained)) {
                precondition(event.wait(untilSignaledValue: 1, timeoutMS: 10_000))
            }
        }
        precondition(maps.needsPreparation)
        try generate(atlas + stormMaps.map(\.1) + [noise, single, stack, rg, color])
        precondition(!maps.needsPreparation)
        for (file, texture) in zip(files, atlas) {
            try checkImage(texture, file: file, channels: 4, flip: true, device: device, queue: queue)
            let coarsestLevel = try read(texture, 4, level: texture.mipmapLevelCount - 1, device: device, queue: queue)
            precondition(coarsestLevel[3] == 255)
        }
        for (channels, image) in stormMaps {
            try checkImage(image, file: folder.appendingPathComponent("storm.webp"), channels: channels, flip: false,
                           device: device, queue: queue)
        }
        let values = try read(noise, 2, device: device, queue: queue)
        for z in 0..<4 {
            for y in 0..<4 {
                let source = z * 32 + (3 - y) * 8
                let target = z * 32 + y * 8
                precondition(values[target..<(target + 8)].elementsEqual(field[source..<(source + 8)]))
            }
        }
        let singleBytes = try read(single, 1, device: device, queue: queue)
        precondition(singleBytes == [12, 13, 14, 9, 10, 11, 6, 7, 8, 3, 4, 5, 0, 1, 2])
        let stackBytes = try read(stack, 1, device: device, queue: queue)
        precondition(stackBytes == Array(red))
        let pairBytes = try read(rg, 2, device: device, queue: queue)
        precondition(pairBytes == Array(field))
        let colorBytes = try read(color, 4, device: device, queue: queue)
        precondition(colorBytes == Array(raw))
        let average = try read(noise, 2, level: 2, device: device, queue: queue)
        precondition(abs(Int(average[0]) - 63) <= 1 && abs(Int(average[1]) - 192) <= 1)
        let blend = try read(color, 4, level: 1, device: device, queue: queue)
        precondition(abs(Int(blend[0]) - 188) <= 1 && abs(Int(blend[1]) - 188) <= 1 && blend[2] == 0 && blend[3] == 8)

        var borrowed = [UInt8(205)] + Array(field) + [UInt8(221)]
        let sourceSpec = description(volume, channels: 2, wrap: 7)
        let saved = try borrowed.withUnsafeMutableBytes { bytes in
            let visible = UnsafeRawBufferPointer(rebasing: UnsafeRawBufferPointer(bytes)[1..<(bytes.count - 1)])
            let (texture, _) = try maps.make(sourceSpec, source: visible)
            bytes.initializeMemory(as: UInt8.self, repeating: 0)
            return texture
        }
        precondition(borrowed.allSatisfy { $0 == 0 })
        try generate([saved])
        let savedBytes = try read(saved, 2, device: device, queue: queue)
        precondition(savedBytes == Array(field))
        let savedMean = try read(saved, 2, level: 2, device: device, queue: queue)
        precondition(savedMean == average)

        let rowStrip = #""width":128,"height":1"#
        let stripBytes = Data((0..<512).map { UInt8($0 & 255) })
        let (mutableRow, _) = try maps.make(description(rowStrip, mips: false), bytes: stripBytes)
        precondition(mutableRow.storageMode == .shared && MetalMaps.rowWritable(mutableRow) && !maps.needsPreparation)
        let rowStripBytes = try read(mutableRow, 4, device: device, queue: queue)
        precondition(rowStripBytes == Array(stripBytes))
        let privateRowDescriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: 128, height: 1, mipmapped: false)
        privateRowDescriptor.storageMode = .private
        guard let privateRow = device.makeTexture(descriptor: privateRowDescriptor) else { fatalError("Private row setup failed") }
        precondition(privateRow.height == 1 && privateRow.depth == 1 && privateRow.mipmapLevelCount == 1)
        precondition(!MetalMaps.rowWritable(privateRow))

        try generate([])
        weak var lost: (any MTLTexture)?
        try autoreleasepool {
            let (temporary, _) = try maps.make(description(pair), bytes: raw)
            lost = temporary
        }
        precondition(lost == nil && !maps.needsPreparation)
        try generate([])
        let (second, _) = try maps.make(description(pair), bytes: raw)
        precondition(second.storageMode == .private && !MetalMaps.rowWritable(second) && maps.needsPreparation)
        try generate([second])
        precondition(!maps.needsPreparation)
        let secondLevelBytes = try read(second, 4, level: 1, device: device, queue: queue)
        precondition(secondLevelBytes == [128, 128, 0, 8])

        let (twoRows, _) = try maps.make(description(#""width":128,"height":2"#, mips: false), bytes: Data(count: 1024))
        precondition(twoRows.storageMode == .private && !MetalMaps.rowWritable(twoRows) && maps.needsPreparation)
        try generate([twoRows])
        precondition(!maps.needsPreparation)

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
        print(device.name, "passed", files.count, "private WebP maps, 2D/3D procedural maps, shared row strip, mipmaps, sampler reuse and invalid inputs")
    }
}
