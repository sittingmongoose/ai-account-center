import Accelerate
import Foundation
import ImageIO
import Metal

final class MetalMaps {
    private enum Failure: Error {
        case invalidSource, invalidSize, invalidChannels, decoding, allocation, encoding
    }

    private struct Map: Decodable {
        let name: String?
        let width, height, depth: Int?
        let channels: Int
        let srgb, flip, repeatX, repeatY, repeatZ, mips, linear: Bool
        let anisotropy: Int

        func format() throws -> MTLPixelFormat {
            switch channels {
            case 1: return srgb ? .r8Unorm_srgb : .r8Unorm
            case 2: return srgb ? .rg8Unorm_srgb : .rg8Unorm
            case 4: return srgb ? .rgba8Unorm_srgb : .rgba8Unorm
            default: throw Failure.invalidChannels
            }
        }
    }

    private struct Sampling: Hashable {
        let repeatX, repeatY, repeatZ, mips, linear: Bool
        let anisotropy: Int
    }

    private struct Pending {
        weak var texture: (any MTLTexture)?
        let fileBacked: Bool
    }

    private static let names: Set<String> = [
        "storm", "dusk", "cloud", "sunrise", "asphalt", "grain", "metropolitan", "polar",
        "supercell", "sealine", "violet", "northsea", "caustic", "lunar", "lime", "lime-relief",
        "strata", "strata-relief", "sandstone", "sandstone-relief", "arid", "arid-relief",
        "basalt", "basalt-relief", "lichen", "lichen-relief"
    ]

    private let device: any MTLDevice
    private let resources: URL
    private let lock = NSLock()
    private var samplers: [Sampling: any MTLSamplerState] = [:]
    private var pending: [Pending] = []

    init(device: any MTLDevice, resources: URL) throws {
        guard resources.isFileURL else { throw Failure.invalidSource }
        self.device = device
        self.resources = resources
    }

    func make(_ description: String, bytes: Data?) throws -> (any MTLTexture, any MTLSamplerState) {
        let map = try JSONDecoder().decode(Map.self, from: Data(description.utf8))
        let format = try map.format()
        let depth = map.depth ?? 1
        let width, height: Int
        let pixels: Data
        switch (map.name, bytes) {
        case (let name?, nil):
            guard Self.names.contains(name), depth == 1 else { throw Failure.invalidSource }
            let url = resources.appendingPathComponent(name).appendingPathExtension("webp")
            guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                  let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { throw Failure.decoding }
            width = image.width
            height = image.height
            guard (1...16_384).contains(width), (1...16_384).contains(height),
                  map.width ?? width == width, map.height ?? height == height else { throw Failure.invalidSize }
            pixels = try decode(image, map: map)
        case (nil, let bytes?):
            let limit = depth > 1 ? 2048 : 16_384
            guard let w = map.width, let h = map.height, (1...2048).contains(depth),
                  (1...limit).contains(w), (1...limit).contains(h),
                  bytes.count == w * h * depth * map.channels else { throw Failure.invalidSize }
            width = w
            height = h
            pixels = map.flip && h > 1 ? flipped(bytes, row: w * map.channels, height: h) : bytes
        default:
            throw Failure.invalidSource
        }

        let descriptor = MTLTextureDescriptor()
        descriptor.textureType = depth > 1 ? .type3D : .type2D
        descriptor.width = width
        descriptor.height = height
        descriptor.depth = depth
        descriptor.pixelFormat = format
        descriptor.mipmapLevelCount = map.mips ? Int.bitWidth - max(width, height, depth).leadingZeroBitCount : 1
        descriptor.storageMode = .shared
        descriptor.usage = .shaderRead
        guard let texture = device.makeTexture(descriptor: descriptor) else { throw Failure.allocation }
        texture.label = map.name
        let row = width * map.channels
        pixels.withUnsafeBytes {
            texture.replace(region: MTLRegionMake3D(0, 0, 0, width, height, depth), mipmapLevel: 0, slice: 0,
                            withBytes: $0.baseAddress!, bytesPerRow: row, bytesPerImage: depth > 1 ? row * height : 0)
        }
        return try lock.withLock {
            let state = try sampler(map)
            if texture.mipmapLevelCount > 1 { pending.append(Pending(texture: texture, fileBacked: map.name != nil)) }
            return (texture, state)
        }
    }

    var needsMipmaps: Bool { lock.withLock { !pending.isEmpty } }

    func generate(commandBuffer: any MTL4CommandBuffer, residency: any MTLResidencySet) throws {
        try lock.withLock {
            guard !pending.isEmpty else { return }
            let textures = pending.compactMap(\.texture)
            if !textures.isEmpty {
                guard commandBuffer.device === device, residency.device === device,
                      let encoder = commandBuffer.makeComputeCommandEncoder() else { throw Failure.encoding }
                for texture in textures {
                    residency.addAllocation(texture)
                    encoder.generateMipmaps(texture: texture)
                }
                if pending.contains(where: \.fileBacked) {
                    encoder.barrier(afterEncoderStages: .blit, beforeEncoderStages: .blit, visibilityOptions: .device)
                    for item in pending where item.fileBacked {
                        if let texture = item.texture { encoder.optimizeContents(forGPUAccess: texture) }
                    }
                }
                encoder.endEncoding()
            }
            pending.removeAll(keepingCapacity: true)
        }
    }

    private func sampler(_ map: Map) throws -> any MTLSamplerState {
        let key = Sampling(repeatX: map.repeatX, repeatY: map.repeatY, repeatZ: map.repeatZ,
                           mips: map.mips, linear: map.linear, anisotropy: min(16, max(1, map.anisotropy)))
        if let cached = samplers[key] { return cached }
        let descriptor = MTLSamplerDescriptor()
        descriptor.supportArgumentBuffers = true
        descriptor.sAddressMode = key.repeatX ? .repeat : .clampToEdge
        descriptor.tAddressMode = key.repeatY ? .repeat : .clampToEdge
        descriptor.rAddressMode = key.repeatZ ? .repeat : .clampToEdge
        descriptor.minFilter = key.linear ? .linear : .nearest
        descriptor.magFilter = descriptor.minFilter
        descriptor.mipFilter = key.mips ? (key.linear ? .linear : .nearest) : .notMipmapped
        descriptor.maxAnisotropy = key.anisotropy
        guard let state = device.makeSamplerState(descriptor: descriptor) else { throw Failure.allocation }
        samplers[key] = state
        return state
    }

    private func flipped(_ bytes: Data, row: Int, height: Int) -> Data {
        var result = Data(count: bytes.count)
        result.withUnsafeMutableBytes { target in
            bytes.withUnsafeBytes { source in
                for slice in stride(from: 0, to: bytes.count, by: row * height) {
                    for y in 0..<height {
                        let offset = slice + (height - 1 - y) * row
                        (target.baseAddress! + slice + y * row).copyMemory(from: source.baseAddress! + offset, byteCount: row)
                    }
                }
            }
        }
        return result
    }

    private func decode(_ image: CGImage, map: Map) throws -> Data {
        let width = image.width, height = image.height
        var rgba = Data(count: width * height * 4)
        try rgba.withUnsafeMutableBytes { (pixels: UnsafeMutableRawBufferPointer) in
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let context = CGContext(data: pixels.baseAddress, width: width, height: height, bitsPerComponent: 8,
                                          bytesPerRow: width * 4, space: space,
                                          bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue)
            else { throw Failure.decoding }
            if map.flip {
                context.translateBy(x: 0, y: CGFloat(height))
                context.scaleBy(x: 1, y: -1)
            }
            context.setBlendMode(.copy)
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            switch image.alphaInfo {
            case .none, .noneSkipFirst, .noneSkipLast: break
            default:
                var source = vImage_Buffer(data: pixels.baseAddress, height: vImagePixelCount(height),
                                           width: vImagePixelCount(width), rowBytes: width * 4)
                var target = source
                guard vImageUnpremultiplyData_RGBA8888(&source, &target, vImage_Flags(kvImageNoFlags)) == kvImageNoError
                else { throw Failure.decoding }
            }
            if map.channels < 4 {
                for index in 0..<(width * height) {
                    pixels[index * map.channels] = pixels[index * 4]
                    if map.channels == 2 { pixels[index * 2 + 1] = pixels[index * 4 + 1] }
                }
            }
        }
        rgba.count = width * height * map.channels
        return rgba
    }
}
