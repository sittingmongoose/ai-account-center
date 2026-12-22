import Metal

@main
struct PipelineChecks {
    typealias Pixel = SIMD4<Float16>

    static let source = """
        #include <metal_stdlib>
        using namespace metal;
        struct Input {
            float3 position [[attribute(0)]];
            float red [[attribute(1)]];
            float2 gb [[attribute(2)]];
            float4 tint [[attribute(3)]];
            float4 x [[attribute(4)]];
            float4 y [[attribute(5)]];
            float4 z [[attribute(6)]];
            float4 w [[attribute(7)]];
        };
        struct Output {
            float4 position [[position]];
            float4 color;
        };
        vertex Output sample_v(Input in [[stage_in]], constant float4& scale [[buffer(0)]]) {
            float4x4 model(in.x, in.y, in.z, in.w);
            return {model * float4(in.position, 1), scale * in.tint * float4(in.red, in.gb, 1)};
        }
        struct Shaded {
            float4 color [[color(0)]];
            float4 depth [[color(1)]];
        };
        fragment Shaded sample_f(Output in [[stage_in]]) { return {in.color, float4(in.position.z)}; }
        struct Point {
            float4 position [[position]];
            float size [[point_size]];
        };
        vertex Point particle_v(Input in [[stage_in]]) { return {float4(in.position, 1), 1}; }
        fragment Shaded particle_f(float4 position [[position]]) { return {float4(1), float4(position.z)}; }
        """

    static func main() throws {
        guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeMTL4CommandQueue() else {
            fatalError("Metal 4 GPU required")
        }
        let library = try device.makeLibrary(source: source, options: nil)
        let cache = try LandscapePipelines(device: device, library: library)
        let attributes = [3, 1, 2, 4, 16].enumerated().map {
            LandscapeAttribute(location: $0.offset, size: $0.element, instance: $0.offset == 4)
        }
        func style(_ blend: String = "opaque", test: Bool = true, write: Bool? = nil,
                   compare: Int = 3, primitive: String = "triangle",
                   inputs: [LandscapeAttribute]? = nil) -> LandscapeStyle {
            LandscapeStyle(key: primitive == "point" ? "particle" : "sample",
                           attributes: inputs ?? attributes, blend: blend, depthTest: test,
                           writesDepth: write ?? test, depthFunc: compare, primitive: primitive)
        }
        let json = """
            {"key":"sample","attributes":[{"location":0,"size":3,"instance":false}],
             "blend":"opaque","depthTest":true,"writesDepth":true,"primitive":"triangle"}
            """
        let decoded = try JSONDecoder().decode(LandscapeStyle.self, from: Data(json.utf8))
        precondition(decoded == style(inputs: [attributes[0]]))
        let variants = ["triangle", "point", "line", "strip"].map { style(primitive: $0) }
        let lightning = LandscapeStyle(key: "particle", attributes: attributes, blend: "add",
                                       depthTest: true, writesDepth: false, depthFunc: 3, primitive: "triangle")
        try cache.warmUp(variants + variants + [lightning])
        let pipelines = try variants.map(cache.pipeline)
        let repeated = try cache.pipeline(style())
        precondition(pipelines[0].state === repeated.state && pipelines[0].depth === repeated.depth)
        precondition(pipelines[2].state === pipelines[3].state && pipelines[1].depth === repeated.depth)
        let readOnly = try cache.pipeline(style(write: false))
        let untested = try cache.pipeline(style(test: false))
        precondition(readOnly.state !== repeated.state && readOnly.depth !== repeated.depth)
        precondition(untested.state === readOnly.state && untested.depth !== readOnly.depth)
        for invalid in [
            style("invalid"), style(compare: -1), style(compare: 8), style(primitive: "invalid"),
            style(inputs: [.init(location: 0, size: 5, instance: false)]),
            style(inputs: [.init(location: 0, size: 4, instance: false, bytes: "unorm")]),
            style(inputs: [.init(location: 0, size: 3, instance: false, bytes: "unknown")]),
            style(inputs: [.init(location: -1, size: 1, instance: false)]),
            style(inputs: [.init(location: 30, size: 1, instance: false)]),
            style(inputs: [.init(location: 28, size: 16, instance: true)]),
            style(inputs: attributes + [.init(location: 7, size: 1, instance: true)])
        ] {
            precondition((try? cache.pipeline(invalid)) == nil)
        }

        let residency = try device.makeResidencySet(descriptor: MTLResidencySetDescriptor())
        func texture(_ format: MTLPixelFormat) -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: format, width: 3, height: 1, mipmapped: false
            )
            descriptor.storageMode = format == .depth32Float ? .private : .shared
            descriptor.usage = .renderTarget
            let texture = device.makeTexture(descriptor: descriptor)!
            residency.addAllocation(texture)
            return texture
        }
        let color = texture(.rgba16Float)
        let depth = texture(.depth32Float)
        let written = texture(.r32Float)
        let pass = MTL4RenderPassDescriptor()
        pass.colorAttachments[0].texture = color
        pass.colorAttachments[0].loadAction = .clear
        pass.colorAttachments[0].storeAction = .store
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0.25, 0.25, 0.25, 0.25)
        pass.colorAttachments[1].texture = written
        pass.colorAttachments[1].loadAction = .clear
        pass.colorAttachments[1].storeAction = .store
        pass.colorAttachments[1].clearColor = MTLClearColorMake(1, 1, 1, 1)
        pass.depthAttachment.texture = depth
        pass.depthAttachment.loadAction = .clear
        pass.depthAttachment.clearDepth = 0.5
        pass.depthAttachment.storeAction = .dontCare
        let tableDescriptor = MTL4ArgumentTableDescriptor()
        tableDescriptor.maxBufferBindCount = 6
        let table = try device.makeArgumentTable(descriptor: tableDescriptor)
        func bind(_ slot: Int, _ data: [Float]) {
            let buffer = data.withUnsafeBytes {
                device.makeBuffer(bytes: $0.baseAddress!, length: $0.count, options: .storageModeShared)!
            }
            residency.addAllocation(buffer)
            table.setAddress(buffer.gpuAddress, index: slot)
        }
        bind(0, [1, 1, 1, 0.5])
        bind(1, [-1, -1, 0.5, 1, -1, 0.5, 0, 1, 0.5])
        bind(2, [2, 2, 2])
        bind(3, [0.5, 0.25, 0.5, 0.25, 0.5, 0.25])
        bind(4, [0.5, 1, 1, 1, 0.5, 1, 1, 1, 0.5, 1, 1, 1])
        var matrices: [Float] = []
        for index in -1...1 {
            matrices += [1.0 / 3, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1 + Float(index) / 2, 0,
                         Float(index) * 2 / 3, 0, 0, 1]
        }
        bind(5, matrices)
        residency.commit()
        let command = device.makeCommandBuffer()!
        let allocator = device.makeCommandAllocator()!
        func draw(_ styles: [LandscapeStyle], expecting expected: [Pixel], readable: [Float] = [1, 1, 1]) throws {
            let draws = try styles.map(cache.pipeline)
            allocator.reset()
            command.beginCommandBuffer(allocator: allocator)
            command.useResidencySet(residency)
            let encoder = command.makeRenderCommandEncoder(descriptor: pass)!
            encoder.setArgumentTable(table, stages: .vertex)
            for pipeline in draws {
                encoder.setRenderPipelineState(pipeline.state)
                encoder.setDepthStencilState(pipeline.depth)
                encoder.drawPrimitives(primitiveType: .triangle, vertexStart: 0, vertexCount: 3, instanceCount: 3)
            }
            encoder.endEncoding()
            command.endCommandBuffer()
            let done = DispatchSemaphore(value: 0)
            let options = MTL4CommitOptions()
            options.addFeedbackHandler { feedback in
                if let error = feedback.error { fatalError(error.localizedDescription) }
                done.signal()
            }
            queue.commit([command], options: options)
            precondition(done.wait(timeout: .now() + 10) == .success)
            var pixels = [Pixel](repeating: .zero, count: 3)
            pixels.withUnsafeMutableBytes {
                color.getBytes($0.baseAddress!, bytesPerRow: $0.count, from: MTLRegionMake2D(0, 0, 3, 1), mipmapLevel: 0)
            }
            precondition(pixels == expected, "\(styles) produced \(pixels), expected \(expected)")
            var depths = [Float](repeating: .nan, count: 3)
            depths.withUnsafeMutableBytes {
                written.getBytes($0.baseAddress!, bytesPerRow: $0.count, from: MTLRegionMake2D(0, 0, 3, 1), mipmapLevel: 0)
            }
            precondition(depths == readable, "\(styles) wrote readable depth \(depths), expected \(readable)")
        }

        let clear = Pixel(repeating: 0.25)
        let sourcePixel = Pixel(1, 0.5, 0.25, 0.5)
        let comparisons = [
            [clear, clear, clear], [sourcePixel, sourcePixel, sourcePixel],
            [sourcePixel, clear, clear], [sourcePixel, sourcePixel, clear],
            [clear, sourcePixel, clear], [clear, sourcePixel, sourcePixel],
            [clear, clear, sourcePixel], [sourcePixel, clear, sourcePixel]
        ]
        let drawn: [Float] = [0.25, 0.5, 0.75]
        for (index, expected) in comparisons.enumerated() {
            let readable = zip(expected, drawn).map { $0 == sourcePixel ? $1 : 1 }
            try draw([style(compare: index)], expecting: expected, readable: readable)
        }
        let added = Pixel(0.75, 0.5, 0.375, 0.75)
        for (blend, pixel) in [
            ("alpha", Pixel(0.625, 0.375, 0.25, 0.625)), ("add", added),
            ("premultiplied", Pixel(1.125, 0.625, 0.375, 0.625)),
            ("premultipliedAdd", Pixel(1.25, 0.75, 0.5, 0.75))
        ] {
            try draw([style(blend, test: false)], expecting: [pixel, pixel, pixel])
        }
        for (blend, rgb) in [("alpha", Pixel(0.625, 0.375, 0.25, 0.75)),
                             ("premultiplied", Pixel(1.125, 0.625, 0.375, 0.75))] {
            var volume = style(blend, test: false)
            volume.volume = true
            try draw([volume], expecting: [rgb, rgb, rgb])
        }
        let less = style("add", compare: 2)
        let twice = Pixel(1.25, 0.75, 0.5, 1.25)
        let nearest: [Float] = [0.25, 1, 1]
        try draw([less, less], expecting: [added, clear, clear], readable: nearest)
        try draw([style("add", write: false, compare: 2), less], expecting: [twice, clear, clear], readable: nearest)
        try draw([style("add", test: false), less], expecting: [twice, added, added], readable: nearest)
        try draw([style("add", write: false, compare: 1)], expecting: [added, added, added])
        func packed(_ slot: Int, _ values: [UInt8]) {
            let buffer = values.withUnsafeBytes {
                device.makeBuffer(bytes: $0.baseAddress!, length: $0.count, options: .storageModeShared)!
            }
            residency.addAllocation(buffer)
            table.setAddress(buffer.gpuAddress, index: slot)
        }
        packed(1, [129, 129, 0, 127, 129, 0, 0, 127, 0])
        packed(2, [255, 255, 255])
        var compact = attributes
        compact[0].bytes = "snorm"
        compact[1].bytes = "unorm"
        for (format, value) in [("unorm", UInt8(255)), ("uint", UInt8(1))] {
            packed(4, [UInt8](repeating: value, count: 9))
            compact[3] = LandscapeAttribute(location: 3, size: 3, instance: false, bytes: format)
            residency.commit()
            try draw([style(test: false, inputs: compact)], expecting: [sourcePixel, sourcePixel, sourcePixel])
        }
        let writer = "struct p1_f_out\n{\n    float4 aacColor [[color(0)]];\n    float4 aacDepth [[color(1)]];\n};\n"
        let reader = "struct p2_f_out\n{\n    float4 aacColor [[color(0)]];\n};\nfragment p2_f_out p2_f(float4 aacScene [[color(1)]]) {}\n"
        precondition(writesReadableDepth(writer, "p1") && !writesReadableDepth(reader + writer, "p2"))
        precondition(!writesReadableDepth(writer, "p2") && !writesReadableDepth(writer, "p"))
        print("Landscape pipeline checks passed on \(device.name)")
        if CommandLine.arguments.contains("--catalog") {
            try checkCatalog(device)
        }
    }

    private static func checkCatalog(_ device: any MTLDevice) throws {
        struct Catalog: Decodable {
            let metal: String
            let styles: [LandscapeStyle]
        }
        let data = FileHandle.standardInput.readDataToEndOfFile()
        let catalog = try JSONDecoder().decode(Catalog.self, from: data)
        precondition(!catalog.styles.isEmpty)
        for style in catalog.styles where style.writesDepth {
            precondition(writesReadableDepth(catalog.metal, style.key), "\(style.key) writes depth but its fragment has no readable depth output")
        }
        let library = try device.makeLibrary(source: catalog.metal, options: nil)
        let cache = try LandscapePipelines(device: device, library: library)
        let preparation = try ContinuousClock().measure { try cache.warmUp(catalog.styles) }
        let warmed = try catalog.styles.map(cache.pipeline)
        let reuse = try ContinuousClock().measure {
            for (style, pipeline) in zip(catalog.styles, warmed) {
                let hit = try cache.pipeline(style)
                precondition(hit.state === pipeline.state && hit.depth === pipeline.depth)
            }
        }
        print("\(warmed.count) landscape styles prepared in \(preparation), reused in \(reuse)")
    }

    static func writesReadableDepth(_ metal: String, _ key: String) -> Bool {
        guard let start = metal.range(of: "struct \(key)_f_out"),
              let end = metal.range(of: "};", range: start.upperBound..<metal.endIndex) else { return false }
        return metal[start.upperBound..<end.lowerBound].contains("[[color(1)]]")
    }
}
