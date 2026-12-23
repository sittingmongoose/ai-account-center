import Foundation
import Metal
import QuartzCore

enum Render {
    static func verify(_ root: URL) throws {
        let viewport = MacViewport(points: CGSize(width: 1710, height: 1112), millimeters: CGSize(width: 290.53, height: 188.93))
        let frames = MacControlFrames(bounds: CGRect(origin: .zero, size: viewport.points), top: 38, bottom: 0)
        try autoreleasepool {
            try render(root, ratio: 0.75, plan: Checks.plan(viewport.layout(), resolution: .auto))
        }
        try autoreleasepool {
            try render(root, ratio: 1, plan: Checks.plan(viewport.layout(controls: frames), resolution: MacLaunch.resolution([:])))
        }
    }

    static func render(_ root: URL, ratio: Double, plan: DisplayPlan) throws {
        let payload = try Data(contentsOf: root.appendingPathComponent("tour.json"))
        let contents = try JSONSerialization.jsonObject(with: payload) as! [String: Any]
        let samples = contents["samples"] as! [String: [String: Any]]
        let device = MTLCreateSystemDefaultDevice()!
        let library = try device.makeLibrary(URL: root.appendingPathComponent("default.metallib"))
        let renderer = try LandscapeRenderer(device: device, library: library, resources: root)
        try renderer.scene.configure(plan.layout)
        let target = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: 2560, height: 1664, mipmapped: false)
        target.storageMode = .shared
        target.usage = [.renderTarget, .shaderRead]
        let texture = device.makeTexture(descriptor: target)!
        let completed = DispatchSemaphore(value: 0)
        renderer.completionProbe = { valid in
            precondition(valid, "Metal rejected a frame")
            completed.signal()
        }
        var frame = try LandscapeFrame(width: texture.width, height: texture.height, ratio: ratio)
        precondition(frame.regions.count == 1 && !frame.joined)
        if plan.resolution == .native { precondition(frame.width == texture.width && frame.height == texture.height) }
        var captured = false
        var gpu = [Double]()
        var peak: Float = 0
        var signatures = Set<Data>()
        for dark in [true, false] {
            let light = dark ? "dark" : "light"
            for name in MacScene.order {
                try autoreleasepool {
                    var sample = samples[name]!
                    sample["dark"] = dark
                    let data = try JSONSerialization.data(withJSONObject: sample)
                    try renderer.set(String(decoding: data, as: UTF8.self))
                    try renderer.scene.recenter()
                    var values = [Float]()
                    for index in 0..<4 {
                        FileHandle.standardOutput.write(Data("Checking \(name) \(light) frame \(index + 1)\n".utf8))
                        frame.reset = index == 0
                        frame.delta = index == 2 ? 500 : 1000 / 60
                        frame.now += frame.delta
                        frame.time = 8 + Double(index) / 60
                        frame.limit = index == 3 ? 4 : 1
                        frame.tracking = index > 0
                        if frame.tracking {
                            try renderer.scene.pose(time: frame.now - 12, offset: index == 1 ? SIMD3(-70, 55, -100) : SIMD3(70, -55, 100), valid: true, now: frame.now)
                        }
                        let control = index < 2 ? #"{"inspect":false,"angle":0}"# : #"{"inspect":true,"angle":0.24}"#
                        try renderer.scene.control(control)
                        guard let result = try renderer.render(frame, into: texture, began: CACurrentMediaTime()),
                              result.draws > 0, result.triangles > 0 else { throw LandscapeFailure.invalidFrame }
                        precondition(completed.wait(timeout: .now() + 5) == .success)
                        let metrics = renderer.metrics
                        precondition(metrics.failed == 0)
                        if metrics.gpuSamples > gpu.count { gpu.append(metrics.gpuMilliseconds) }
                        if !captured, let state = try renderer.scene.capture() {
                            let settings = try JSONSerialization.jsonObject(with: Data(state.utf8)) as! [String: Any]
                            let config = settings["config"] as! [String: Any]
                            let layout = try JSONSerialization.jsonObject(with: Data(plan.layout.utf8)) as! [String: Any]
                            let size = settings["size"] as! [String: Double]
                            precondition(config["window"] as? Bool == true && config["mode"] as? String == "flat")
                            precondition(config["eyeX"] as? Int == 0 && config["eyeY"] as? Int == 0 && config["eyeZ"] as? Int == 550)
                            let expected = layout["config"] as! [String: Any]
                            for key in ["widthMm", "heightMm"] {
                                precondition(config[key] as? Double == expected[key] as? Double)
                            }
                            for (key, value) in layout["size"] as! [String: Double] { precondition(size[key] == value) }
                            precondition(size["bufferWidth"] == Double(frame.width) && size["bufferHeight"] == Double(frame.height))
                            precondition(size["outputWidth"] == Double(texture.width) && size["outputHeight"] == Double(texture.height))
                            captured = true
                        }
                        let (maximum, signature) = inspect(texture, ceiling: frame.limit)
                        precondition(signatures.insert(signature).inserted, "Repeated output for \(name)")
                        values.append(maximum)
                        peak = max(peak, maximum)
                    }
                    print(name, light, "overview / shifted / detail / extended peak", values)
                }
            }
        }
        precondition(captured && peak > 1)
        gpu.sort()
        precondition(gpu.count == signatures.count)
        print(frame.width, "x", frame.height, "GPU ms median / p95", gpu[gpu.count / 2], gpu[gpu.count * 95 / 100],
              "over 60 Hz budget", gpu.filter { $0 > 1000 / 60 }.count)
        print("PASS", signatures.count, "distinct offscreen frames on", device.name)
        try frozenViews(samples, renderer: renderer, texture: texture, completed: completed, frame: frame)
    }

    static func frozenViews(_ samples: [String: [String: Any]], renderer: LandscapeRenderer, texture: any MTLTexture,
                            completed: DispatchSemaphore, frame previous: LandscapeFrame) throws {
        var frame = previous
        frame.reset = true
        frame.time = 8
        frame.tracking = true
        frame.limit = 1
        frame.delta = 1000
        let targets: [SIMD3<Double>] = [.zero, .zero, SIMD3(-80, -55, 0), SIMD3(-80, 55, 0),
                                         SIMD3(0, 0, -140), SIMD3(0, 0, 140), .zero]
        for name in MacScene.order {
            try autoreleasepool {
                let data = try JSONSerialization.data(withJSONObject: samples[name]!)
                try renderer.set(String(decoding: data, as: UTF8.self))
                for detail in [false, true] {
                    try renderer.scene.control(#"{"inspect":\#(detail),"angle":0}"#)
                    var images = [Data]()
                    for target in targets {
                        try renderer.scene.recenter()
                        for step in 0..<30 {
                            frame.now += frame.delta / 30
                            let offset = target * min(Double(step) / 18, 1)
                            try renderer.scene.pose(time: frame.now - 12, offset: offset, valid: true, now: frame.now)
                        }
                        guard let result = try renderer.render(frame, into: texture, began: CACurrentMediaTime()),
                              result.draws > 0, result.triangles > 0 else { throw LandscapeFailure.invalidFrame }
                        precondition(completed.wait(timeout: .now() + 5) == .success)
                        precondition(renderer.scene.eyeTime == frame.now - 12)
                        images.append(inspect(texture, ceiling: frame.limit).1)
                    }
                    let pairs = [(1, 2), (2, 3), (1, 4), (1, 5), (4, 5)]
                    let moved = pairs.map { changedPixels(images[$0.0], images[$0.1]) }
                    let returned = changedPixels(images[1], images[6])
                    print("Frozen", name, detail ? "close-up" : "overview", moved, "return", returned)
                    precondition(returned == 0, "The frozen view did not return to center in \(name)")
                    precondition(moved.allSatisfy { $0 >= 0.01 }, "Missing motion in \(name)")
                }
            }
        }
        precondition(renderer.metrics.failed == 0)
        print("PASS frozen left sweep, approach, retreat and return across both views of every scene")
    }

    static func changedPixels(_ first: Data, _ second: Data) -> Double {
        let stride = MemoryLayout<SIMD4<Float16>>.stride
        precondition(first.count == second.count && !first.isEmpty && first.count.isMultiple(of: stride))
        return first.withUnsafeBytes { a in
            second.withUnsafeBytes { b in
                var changed = 0
                for index in Swift.stride(from: 0, to: a.count, by: stride) {
                    let left = a.loadUnaligned(fromByteOffset: index, as: SIMD4<Float16>.self)
                    let right = b.loadUnaligned(fromByteOffset: index, as: SIMD4<Float16>.self)
                    if max(abs(left.x - right.x), abs(left.y - right.y), abs(left.z - right.z)) > 0.01 { changed += 1 }
                }
                return Double(changed) / Double(first.count / stride)
            }
        }
    }

    static func inspect(_ texture: any MTLTexture, ceiling: Float) -> (Float, Data) {
        let count = texture.width * texture.height
        var pixels = [SIMD4<Float16>](repeating: .zero, count: count)
        pixels.withUnsafeMutableBytes {
            texture.getBytes($0.baseAddress!, bytesPerRow: texture.width * 8,
                             from: MTLRegionMake2D(0, 0, texture.width, texture.height), mipmapLevel: 0)
        }
        var high: Float16 = 0
        var low = Float16.infinity
        var signature = Data()
        for (index, pixel) in pixels.enumerated() {
            precondition(pixel.w == 1 && pixel.x.isFinite && pixel.y.isFinite && pixel.z.isFinite)
            let value = max(pixel.x, pixel.y, pixel.z)
            high = max(high, value)
            low = min(low, value)
            if index.isMultiple(of: 4093) { withUnsafeBytes(of: pixel) { signature.append(contentsOf: $0) } }
        }
        precondition(high - low > 0.05 && Float(high) <= ceiling + 0.001)
        return (Float(high), signature)
    }
}
