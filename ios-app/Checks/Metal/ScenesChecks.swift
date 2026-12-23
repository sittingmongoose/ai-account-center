import CoreGraphics
import Foundation
import ImageIO
import JavaScriptCore
import Metal
import QuartzCore

@main
struct ScenesChecks {
    static let codes: [UInt8] = (0...65535).map {
        let light = Float(Float16(bitPattern: UInt16($0)))
        guard light.isFinite, light > 0 else { return 0 }
        let display = light < 0.0031308 ? 12.92 * light : 1.055 * powf(light, 1 / 2.4) - 0.055
        return UInt8((min(display, 1) * 255).rounded())
    }

    static func evidence(_ image: any MTLTexture, output: URL, limit: Float, backdrop: SIMD3<Float>) {
        let w = image.width
        let h = image.height
        let count = w * h
        var half = [UInt16](repeating: 0, count: 4 * count)
        half.withUnsafeMutableBytes {
            image.getBytes($0.baseAddress!, bytesPerRow: w * 8, from: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0)
        }
        var pixels = Data(count: count * 4)
        let ground = (0..<3).map { Float16(backdrop[$0]) }
        var low = 255, high = 0, covered = 0, peak: Float = 0, valid = true, opaque = true
        pixels.withUnsafeMutableBytes { bytes in
            let p = bytes.bindMemory(to: UInt8.self)
            for i in 0..<count {
                let index = i * 4
                var drawn = false
                for c in 0..<3 {
                    let value = half[index+c]
                    p[index+c] = codes[Int(value)]
                    let sample = Float(Float16(bitPattern: value))
                    valid = valid && sample.isFinite
                    peak = max(peak, sample)
                    drawn = drawn || abs(sample - Float(ground[c])) > Float(ground[c].ulp)
                }
                p[index+3] = 255
                let average = (Int(p[index])+Int(p[index+1])+Int(p[index+2])) / 3
                low = min(low, average)
                high = max(high, average)
                opaque = opaque && Float16(bitPattern: half[index+3]) == 1
                if drawn { covered += 1 }
            }
        }
        print(output.lastPathComponent,"lit",covered,"range",low,high,"linear peak",peak)
        precondition(opaque)
        precondition(valid && peak <= limit + 0.001 && high > low + 32 && covered > count / 2)
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        let frame = CGImage(width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w*4,
                            space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                            provider: CGDataProvider(data: pixels as CFData)!, decode: nil,
                            shouldInterpolate: false, intent: .defaultIntent)!
        let writer = CGImageDestinationCreateWithURL(output as CFURL, "public.png" as CFString, 1, nil)!
        CGImageDestinationAddImage(writer, frame, nil)
        precondition(CGImageDestinationFinalize(writer))
    }

    static func waitForGPU(_ renderer: LandscapeRenderer) {
        let deadline = CACurrentMediaTime() + 15
        while renderer.metrics.inFlight > 0 && CACurrentMediaTime() < deadline {
            Thread.sleep(forTimeInterval: 0.0002)
        }
        precondition(renderer.metrics.inFlight == 0)
        precondition(renderer.metrics.failed == 0, renderer.metrics.lastError ?? "GPU error")
    }

    struct RoadReflections {
        var previous = [Double]()
        var velocity = [Double]()
        var flashes = [[Double](), [Double]()]
        var light = [0.0, 0.0]
        var highlights = [0.0, 0.0]
        let lengths = [16, 18]
        let rows = 23

        mutating func sample(_ texture: any MTLTexture, frame: Int) {
            guard frame >= 4 else { return }
            let x = 1390.0 - 0.011 * Double(frame)
            let y = 1736.3 + 0.451 * Double(frame)
            let rx = x - floor(x), ry = y - floor(y)
            let columns = lengths[0] + lengths[1] + 1
            let crop = MTLRegionMake2D(Int(x), Int(y), columns, rows + 1)
            var pixels = [UInt16](repeating: 0, count: columns * (rows + 1) * 4)
            pixels.withUnsafeMutableBytes {
                texture.getBytes($0.baseAddress!, bytesPerRow: columns * 8, from: crop, mipmapLevel: 0)
            }
            func luma(_ i: Int) -> Double {
                let r = Double(codes[Int(pixels[4 * i])])
                let g = Double(codes[Int(pixels[4 * i + 1])])
                let b = Double(codes[Int(pixels[4 * i + 2])])
                return 0.263 * r + 0.637 * g + 0.100 * b
            }
            var values = [Double]()
            var next = [Double]()
            var peak = [0.0, 0.0]
            for row in 0..<rows {
                for col in 0..<(columns - 1) {
                    let j = row * columns + col
                    let top = luma(j) * (1 - rx) + luma(j + 1) * rx
                    let bottom = luma(j + columns) * (1 - rx) + luma(j + columns + 1) * rx
                    let value = top * (1 - ry) + bottom * ry
                    let lamp = col < lengths[0] ? 0 : 1
                    let slot = values.count
                    if !previous.isEmpty {
                        let delta = value - previous[slot]
                        if !velocity.isEmpty { flashes[lamp].append(abs(delta - velocity[slot])) }
                        next.append(delta)
                    }
                    values.append(value)
                    light[lamp] += value
                    peak[lamp] = max(peak[lamp], value)
                }
            }
            for i in peak.indices { highlights[i] += peak[i] }
            previous = values
            velocity = next
        }

        func verify() {
            for i in lengths.indices {
                precondition(flashes[i].count == 115 * lengths[i] * rows)
                let flash = flashes[i].sorted()[flashes[i].count * 99 / 100]
                let brightness = light[i] / Double(117 * lengths[i] * rows)
                let peak = highlights[i] / 117
                print("Skyline lamp", i, "road brightness", brightness, "highlight", peak, "flicker p99", flash)
                precondition((87...101).contains(brightness) && peak > 200 && flash < 32)
            }
        }
    }

    struct Reel: Codable {
        struct Shot: Codable {
            let kind: String
            let clock: Double
            let turn: Double
            let detail: Bool?
            let spread: Bool?
            let select: Int?
            let tap: Double?
            let approach: Double?
            let returnAt: Double?
        }
        let seconds: Int
        let scenes: [Shot]
    }

    struct SoundTrace: Encodable {
        struct Moment: Encodable {
            let kind: String?
            let clock: Double?
            let pan: [Double]?
            let levels: [Double]?
        }
        let reel: Reel
        let rate: Int
        var moments = [Moment]()
    }

    static func export(_ reel: Reel, rate: Int, renderer: LandscapeRenderer, samples: [String:Any],
                       texture: any MTLTexture, input: LandscapeFrame, witness: FoldedWitness?) throws {
        let audioFile = ProcessInfo.processInfo.environment["AUDIO_TRACE"]
        var trace = SoundTrace(reel: reel, rate: rate)
        let record: ((LandscapeSound) -> Void)? = audioFile == nil ? nil : { sound in
            trace.moments.append(.init(kind: sound.kind, clock: sound.time, pan: sound.pan, levels: sound.levels))
        }
        let output = witness?.image ?? texture
        let width = output.width, height = output.height
        var raw = [UInt16](repeating: 0, count: width * height * 4)
        var rgba = Data(count: raw.count)
        let region = MTLRegionMake2D(0,0,width,height)
        for (index,shot) in reel.scenes.enumerated() {
            var sample = samples[shot.kind] as! [String: Any]
            sample["reason"] = index == 0 ? "entry" : "exhibit"
            let chart = sample["chart"] as! [String:Any]
            let items = chart["items"] as! [[String:Any]]
            let token = try JSONSerialization.data(withJSONObject:sample)
            try renderer.set(String(decoding:token,as:UTF8.self))
            let frames = rate * reel.seconds
            for number in 0..<frames {
                try autoreleasepool {
                    let time = Double(number) / Double(rate)
                    let progress = time / Double(reel.seconds)
                    var frame = input
                    frame.delta = 1000 / Double(rate)
                    frame.reset = number == 0
                    frame.now = Double(index * frames + number) * frame.delta
                    frame.time = time + shot.clock
                    frame.progress = min(1,time / (index == 0 ? 2.15 : 1.8))
                    if let tap = shot.tap, let selection = shot.select, number == Int((tap * Double(rate)).rounded()) {
                        let id = items[selection]["id"] as! String
                        let change = try JSONSerialization.data(withJSONObject:["reason":"selection","selected":id])
                        try renderer.set(String(decoding:change,as:UTF8.self))
                        frame.reset = true
                    }
                    func ease(_ x: Double) -> Double {
                        let c = max(0, min(1, x))
                        return c * c * c * (10 + c * (-15 + 6 * c))
                    }
                    let orbit = shot.turn * sin(.pi * progress) * sin(2 * .pi * progress)
                    let inspect = shot.detail == true && time >= (shot.approach ?? 3.24) && time < (shot.returnAt ?? 6.58)
                    let spread = shot.spread == true ? ease((time - (shot.approach ?? 4.1)) / 0.8)
                        * ease(((shot.returnAt ?? 6.64) + 0.78 - time) / 0.78) : 0
                    try renderer.scene.control(#"{"angle":\#(orbit),"inspect":\#(inspect),"spread":\#(spread)}"#)
                    if let witness {
                        try renderer.scene.configure(witness.layout(frame.now * .pi / 4000))
                    }
                    let result = try renderer.render(frame, into: texture, recordedSound: record)
                    precondition(result != nil)
                    waitForGPU(renderer)
                    try witness?.capture()
                    raw.withUnsafeMutableBytes {
                        output.getBytes($0.baseAddress!, bytesPerRow: width*8, from: region, mipmapLevel: 0)
                    }
                    rgba.withUnsafeMutableBytes { data in
                        let pixels = data.bindMemory(to: UInt8.self)
                        raw.withUnsafeBufferPointer { half in
                            codes.withUnsafeBufferPointer { srgb in
                                for i in stride(from: 0, to: half.count, by: 4) {
                                    pixels[i] = srgb[Int(half[i])]
                                    pixels[i+1] = srgb[Int(half[i+1])]
                                    pixels[i+2] = srgb[Int(half[i+2])]
                                    pixels[i+3] = 255
                                }
                            }
                        }
                    }
                    try FileHandle.standardOutput.write(contentsOf: rgba)
                }
            }
            FileHandle.standardError.write(Data("Completed \(shot.kind), \(frames) frames\n".utf8))
        }
        if let audioFile {
            precondition(trace.moments.count == rate * reel.seconds * reel.scenes.count)
            try JSONEncoder().encode(trace).write(to: URL(fileURLWithPath: audioFile), options: .atomic)
        }
    }

    static func checkPoseDelivery() {
        var poses = DisplayPoses()
        func append(_ t: Int, valid: Bool = true, lag: Int = 40) {
            let eye = SIMD3(Float(t), Float(-t), 1)
            poses.append(valid ? eye : nil, capture: Double(t) / 1000, arrival: Double(t + lag) / 1000)
        }
        func times(_ source: DisplayPoses) -> [Int] {
            var samples = [Int]()
            source.forEach { sample in
                let time = Int(sample.time.rounded())
                if sample.valid {
                    precondition(sample.offset == SIMD3(Double(time), Double(-time), 1))
                } else {
                    precondition(sample.offset == .zero)
                }
                precondition(Int(sample.arrival.rounded()) == time + (time == 115 ? 48 : 40))
                samples.append(sample.valid ? time : -time)
            }
            return samples
        }
        append(100)
        let submitted = poses
        append(115, lag: 48)
        append(115)
        append(114)
        append(134)
        precondition(times(submitted) == [100] && times(poses) == [100, 115, 134])
        for t in [151, 167, 184, 200] { append(t) }
        precondition(times(poses) == [134, 151, 167, 184, 200])
        append(217, valid: false)
        append(250)
        precondition(times(poses) == [-217, 250])
        for t in [267, 284, 300, 317] { append(t) }
        precondition(times(poses) == [-217, 250, 267, 284, 300, 317])
        append(334)
        precondition(times(poses) == [-217, 267, 284, 300, 317, 334])
        append(351, valid: false)
        append(368, valid: false)
        append(368)
        append(350)
        precondition(times(poses) == [-368])
        append(385)
        precondition(times(poses) == [-368, 385])
        poses = DisplayPoses()
        poses.append(nil, capture: .nan, arrival: 1)
        precondition(times(poses).isEmpty)
    }

    static func checkSceneUploads(_ device: any MTLDevice, _ library: any MTLLibrary, _ root: URL) throws {
        let data = try LandscapeData(device: device, pipelines: LandscapePipelines(device: device, library: library), resources: root)
        let context = JSContext()!
        data.install(in: context)
        let queue = try MetalFlights(device: device)
        func start(_ id: Int, _ value: Int, linear: Bool = true) throws {
            let code = #"""
            __aacBind(2,\#(id),'{"width":128,"height":1,"channels":4,"srgb":false,"flip":false,"mips":false,"linear":\#(linear),"repeatX":false,"repeatY":false,"repeatZ":false,"anisotropy":1}',new Uint8Array(516).fill(\#(value),4).subarray(4))
            """#
            context.evaluateScript(code)
            precondition(context.exception == nil)
            try data.check()
        }
        func release(_ id: Int) throws {
            context.evaluateScript("__aacBind(0,\(id),'',null)")
            try data.check()
        }
        func sample(_ id: Int, _ value: UInt8, _ flight: MetalFlight) throws -> ObjectIdentifier {
            let texture = try data.image(id, flight: flight).texture
            var pixels = [UInt8](repeating: 0, count: 512)
            pixels.withUnsafeMutableBytes {
                texture.getBytes($0.baseAddress!, bytesPerRow: 512, from: MTLRegionMake2D(0, 0, 128, 1), mipmapLevel: 0)
            }
            precondition(pixels.allSatisfy { $0 == value })
            return ObjectIdentifier(texture)
        }
        let a = try queue.begin()!
        let b = try queue.begin()!
        try start(1, 25)
        let first = try sample(1, 25, a)
        let held = try data.image(1, flight: b).texture
        try release(1)
        queue.abort(a)
        try start(2, 42)
        let second = try sample(2, 42, b)
        let other = try data.image(2, flight: b).texture
        precondition(second != first)
        try start(3, 63, linear: false)
        let third = try sample(3, 63, b)
        precondition(third != first && third != second)
        try release(2)
        try release(3)
        queue.abort(b)
        var known = Set<ObjectIdentifier>()
        for i in 4...18 {
            let flight = try queue.begin()!
            try start(i, i)
            let id = try sample(i, UInt8(i), flight)
            if i > 4 {
                let prior = try sample(i-1, UInt8(i-1), flight)
                precondition(prior != id)
                try release(i-1)
            }
            known.insert(id)
            queue.abort(flight)
        }
        withExtendedLifetime((held, other)) {
            precondition(known == [first,second])
        }
        var source = Array(repeating: UInt8(0), count: 512)
        func vertex(_ step: Int, _ extent: Int?, _ count: Int = 512) throws {
            let flight = try queue.begin()!
            data.slot = flight.slot
            if let extent {
                let checked = abs(extent) < count && extent != 0 && count == source.count
                let start = checked && extent < 0 ? count + extent : 0
                let end = checked && extent > 0 ? extent : count
                if count != source.count { source = [UInt8](repeating: 0, count: count) }
                for i in start..<end { source[i] = UInt8(step) }
                context.evaluateScript("globalThis.v=new Uint8Array([\(source.map(String.init).joined(separator: ","))]); __aacBind(1,123,'\(extent)',v)")
                precondition(context.exception == nil)
                try data.check()
            }
            let out = try data.buffer(123, flight: flight)
            let bytes = UnsafeRawBufferPointer(start: out.contents, count: out.length)
            precondition(bytes.elementsEqual(source))
            queue.abort(flight)
        }
        let extents: [Int?] = [0, -20, -16, -28, -20, nil, nil, -12, -14, -4, -28, nil, 40, 20, nil, nil, 20, 0, -10, 600, nil]
        for (step, extent) in extents.enumerated() {
            try vertex(step, extent)
        }
        try vertex(22, 80, 1024)
        try vertex(23, -12)
        try vertex(24, nil)
        try vertex(25, nil)
        try vertex(26, nil)
    }

    static func run() throws {
        let env = ProcessInfo.processInfo.environment
        let resources = URL(filePath: CommandLine.arguments[1], directoryHint: .isDirectory)
        let output = URL(filePath: CommandLine.arguments[2], directoryHint: .isDirectory)
        let device = MTLCreateSystemDefaultDevice()!
        let library = try device.makeLibrary(URL: resources.appendingPathComponent("default.metallib"))
        checkPoseDelivery()
        try checkSceneUploads(device, library, resources)
        let started = CACurrentMediaTime()
        let renderer = try LandscapeRenderer(device: device, library: library, resources: resources, samples: Int(env["MSAA"] ?? "") ?? 4)
        print("Metal sample count", renderer.samples)
        if env["REEL"] == nil {
            print("Device", device.name, "loaded in", CACurrentMediaTime() - started, "capabilities", renderer.capabilities)
        }
        let eyeSide = Int(env["EYE"] ?? "")
        let sway = env["SWAY"] == "1"
        let entrance = env["ENTRANCE"] == "1"
        let adaptive = env["AUTO"] == "1"
        let paced = env["PACED"] == "1"
        if paced && (env["NO_SHOTS"] == nil || env["REEL"] != nil) { throw LandscapeFailure.invalidFrame }
        if sway && eyeSide == nil { throw LandscapeFailure.invalidFrame }
        let folded = env["FOLD"] == "1" || eyeSide != nil
        let name = env["MODE"] ?? "native"
        let method = LandscapeResolve(rawValue: name)!
        let ratio = Double(env["RATIO"] ?? "") ?? (method == .native ? 1 : 0.76)
        let width = Int(env["W"] ?? "") ?? 900
        let height = Int(env["H"] ?? "") ?? 1200
        let repetitions = Int(env["COUNT"] ?? "") ?? 2
        let seconds = Double(env["TIME"] ?? "") ?? 12.54
        let close = env["CLOSE"] == "1"
        guard let yaw = Double(env["YAW"] ?? "0"), yaw.isFinite,
              let spread = Double(env["SPREAD"] ?? "0"), (0...1).contains(spread) else { throw LandscapeFailure.invalidFrame }
        let selectionInterval = Int(env["SELECT"] ?? "") ?? 0
        let refreshInterval = Int(env["REFRESH"] ?? "") ?? 0
        let tracking = env["TRACKING"] == "1"
        if tracking && (sway || env["NO_SHOTS"] == nil) { throw LandscapeFailure.invalidFrame }
        let profiling = env["TIMESTAMPS"] == "1"
        if profiling && paced { throw LandscapeFailure.invalidFrame }
        let exerciseScaling = env["RESIZE"] == "1"
        if adaptive && (method == .spatial || exerciseScaling) { throw LandscapeFailure.invalidFrame }
        let limit = Float(env["HDR"] ?? "") ?? 1
        let backdropParts = (env["BACKDROP"] ?? "0,0,0").split(separator: ",").compactMap { Float($0) }
        guard backdropParts.count == 3 else { throw LandscapeFailure.invalidFrame }
        let backdrop = SIMD3<Float>(backdropParts)
        let input = try LandscapeFrame(width: width, height: height, ratio: ratio, hinge: folded ? 0.5 : nil)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false)
        descriptor.storageMode = paced ? .private : .shared
        descriptor.usage = eyeSide == nil ? .renderTarget : [.renderTarget, .shaderRead]
        let texture = device.makeTexture(descriptor: descriptor)!
        let outputs = [texture] + (paced ? (0..<2).map { _ in device.makeTexture(descriptor: descriptor)! } : [])
        let timestampDescription = MTL4CounterHeapDescriptor()
        timestampDescription.count = 5
        timestampDescription.type = .timestamp
        let heap = try profiling ? device.makeCounterHeap(descriptor: timestampDescription) : nil
        let frequency = profiling ? Double(device.queryTimestampFrequency()) : 0
        let witness = try eyeSide.map { try FoldedWitness(source: texture, side: $0) }
        guard witness == nil || !exerciseScaling else { throw LandscapeFailure.invalidFrame }
        let setup = """
        {"config":{"mode":"\(folded ? "duo" : "flat")","widthMm":110.93,"heightMm":157.72,"hinge":0.5,"angle":105},
         "size":{"width":\(width/2),"height":\(height/2),"top":\(height/17),"bottom":\(height*43/100)}}
        """
        try renderer.scene.configure(witness?.layout(Double(env["PHASE"] ?? "") ?? 0) ?? setup)
        if let path = env["REEL"] {
            let reelData = try Data(contentsOf: URL(filePath: path))
            let reel = try JSONDecoder().decode(Reel.self, from: reelData)
            guard let tour = try JSONSerialization.jsonObject(with: reelData) as? [String: Any],
                  let scenes = tour["samples"] as? [String: Any] else { throw LandscapeFailure.invalidFrame }
            let rate = Int(env["RATE"] ?? "") ?? 60
            guard (1...120).contains(rate) else { throw LandscapeFailure.invalidFrame }
            try export(reel, rate: rate, renderer: renderer, samples: scenes, texture: texture, input: input, witness: witness)
            return
        }
        let week = env["WEEK"] == "1"
        let fixture = resources.appendingPathComponent(week ? "tour.json" : "samples.json")
        guard let payload = try JSONSerialization.jsonObject(with: Data(contentsOf: fixture)) as? [String: Any],
              let samples = (week ? payload["samples"] : payload) as? [String: Any] else {
            throw LandscapeFailure.invalidFrame
        }
        let numeric = env["NUMERIC"] == "1"
        let updates = payload["updates"] as? [[String: Any]] ?? []
        if numeric && updates.isEmpty { throw LandscapeFailure.invalidFrame }
        let tasks = CommandLine.arguments.count > 3 ? Array(CommandLine.arguments.dropFirst(3)) : samples.keys.sorted()
        let road = env["ROAD_REFLECTIONS"] == "1"
        if road {
            guard tasks == ["skyline"], week, !paced, !sway, !close, !entrance, !tracking,
                  eyeSide == 1152, width == 1878, height == 2670, repetitions == 121, seconds == 28,
                  env["OPENING"] == "126.02", env["EYE_HEIGHT"] == "247", env["EYE_DISTANCE"] == "182",
                  env["TABLETOP"] == "1", env["HALF_BEND"] == "3.1" else { throw LandscapeFailure.invalidFrame }
        }
        for title in tasks {
            var reflections = RoadReflections()
            var passes = [[Double]](repeating: [], count: 4)
            let startMemory = device.currentAllocatedSize
            let selection = try JSONSerialization.data(withJSONObject: samples[title]!)
            let chart = (samples[title] as! [String: Any])["chart"] as! [String: Any]
            let ids = (chart["items"] as! [[String: Any]]).map { $0["id"] as! String }
            var adoptedPages = 0
            var selections = [Double](), changedFrames = [Double](), refreshes = [Double]()
            if tracking { try renderer.scene.recenter() }
            let setupStart = CACurrentMediaTime()
            try renderer.set(String(decoding: selection, as: UTF8.self))
            try renderer.scene.control(#"{"inspect":\#(close),"angle":\#(yaw),"spread":\#(spread)}"#)
            var cpu = [Double](), gpu = [Double](), frameTimes = [Double]()
            var budget = DisplayBudget(after: renderer.metrics.gpuSamples)
            var scales = [Int: Int]()
            var changes = 0
            var submitted: LandscapeResult?
            var pending = [Double:(slot: Int, index: Int, change: Bool, committed: Double)]()
            var sequence = renderer.metrics.gpuSamples
            var missed = 0, peak = 0
            var waits = [Double]()
            var due = CACurrentMediaTime()
            let period = 1.0 / 120
            let cold = min(5, repetitions-1)
            func collect() {
                let metrics = renderer.metrics
                precondition(metrics.failed == 0, metrics.lastError ?? "GPU error")
                for sample in metrics.completions(after: sequence) {
                    sequence = sample.sequence
                    guard let entry = pending.removeValue(forKey: sample.began) else {
                        preconditionFailure("Missing submission for completion")
                    }
                    if entry.index < cold { continue }
                    precondition(sample.frame >= sample.gpu && sample.gpu > 0)
                    gpu.append(sample.gpu)
                    frameTimes.append(sample.frame)
                    if entry.change { changedFrames.append(sample.frame) }
                    precondition(entry.committed >= sample.began && sample.gpuStart >= entry.committed)
                    waits.append((sample.gpuStart - entry.committed) * 1000)
                }
            }
            func slot(_ index: Int) -> Int {
                if !paced { return 0 }
                let deadline = CACurrentMediaTime() + 15
                while CACurrentMediaTime() < deadline {
                    let now = CACurrentMediaTime()
                    if now > due + period {
                        let skipped = Int((now - due) / period)
                        if index >= cold { missed += skipped }
                        due += period * Double(skipped)
                    }
                    if due > now { Thread.sleep(forTimeInterval: due - now) }
                    due += period
                    collect()
                    if let vacant = outputs.indices.first(where: { i in !pending.values.contains { $0.slot == i } }) {
                        return vacant
                    }
                    if index >= cold { missed += 1 }
                }
                preconditionFailure("No offscreen Metal target completed")
            }
            for i in 0..<repetitions {
                try autoreleasepool {
                    let current = slot(i)
                    let frameStart = CACurrentMediaTime()
                    let select = selectionInterval > 0 && i > 0 && i % selectionInterval == 0
                    let refresh = refreshInterval > 0 && i > 0 && i % refreshInterval == 0
                    if refresh {
                        var update = samples[title] as! [String: Any]
                        var content = chart
                        var rows = content["items"] as! [[String: Any]]
                        let next = i / refreshInterval
                        if numeric {
                            content = (updates[(next - 1) % updates.count][title] as! [String: Any])["chart"] as! [String: Any]
                            rows = content["items"] as! [[String: Any]]
                        } else if title == "heat" {
                            let row = next % rows.count
                            let total = (rows[row]["value"] as! Double) + Double(next) / 100
                            rows[row]["value"] = total
                            rows[row]["text"] = String(format: "$%.2f",total)
                            content["max"] = max(content["max"] as! Double, total)
                        } else {
                            rows[next % rows.count]["cached"] = true
                        }
                        content["items"] = rows
                        update["chart"] = content
                        let body = try JSONSerialization.data(withJSONObject:update)
                        try renderer.set(String(decoding:body, as:UTF8.self))
                        refreshes.append((CACurrentMediaTime() - frameStart) * 1000)
                    } else if select {
                        let offset = (i / selectionInterval) % ids.count
                        let id = ids[env["REVERSE"] == "1" ? (ids.count - offset) % ids.count : offset]
                        let token = try JSONSerialization.data(withJSONObject: ["selected": id, "reason": "selection"])
                        let start = CACurrentMediaTime()
                        if try renderer.set(String(decoding: token, as: UTF8.self)) { adoptedPages += 1 }
                        selections.append((CACurrentMediaTime() - start) * 1000)
                    }
                    var frame = input
                    if adaptive {
                        let previous = budget.ratio
                        let stats = renderer.metrics
                        budget.sample(stats, fps: 120, thermal: .nominal)
                        if previous != budget.ratio { changes += 1 }
                        scales[Int((budget.ratio * 100).rounded()), default: 0] += 1
                        frame = try LandscapeFrame(width: width, height: height, ratio: budget.ratio, hinge: folded ? 0.5 : nil)
                    }
                    frame.resolve = method
                    frame.adaptiveTemporal = adaptive && method == .temporal
                    frame.reset = i == 0 || select || refresh
                    if exerciseScaling {
                        let step = i / 10
                        let hinge: Double? = [0.50, 0.55, 0.43, nil][step % 4]
                        let ratio = [0.72,0.82,0.67,1.0][step % 4]
                        frame = try LandscapeFrame(width: width, height: height, ratio: ratio, hinge: hinge)
                        frame.resolve = [.temporal, .spatial, .temporal, .native][step % 4]
                        frame.reset = i % 10 == 0
                        frame.effects = step % 2 == 0
                        let geometry = setup.replacingOccurrences(of: #""hinge":0.5"#, with: #""hinge":\#(hinge ?? 0.5)"#)
                            .replacingOccurrences(of: #""mode":"duo""#, with: hinge == nil ? #""mode":"flat""# : #""mode":"duo""#)
                        if i % 10 == 0 { try renderer.scene.configure(geometry) }
                    }
                    frame.now = Double(i) * 1000 / 120
                    frame.time = seconds + Double(i) / 120
                    frame.progress = entrance ? min(1,frame.now / 1960) : (Double(env["PROGRESS"] ?? "") ?? 1)
                    if tracking {
                        frame.tracking = true
                        frame.now += 100
                        if i % 2 == 0 {
                            let sampleTime = frame.now - 18
                            let phase = (sampleTime - 100) * .pi / 4000
                            let offset = SIMD3(62 * sin(phase), 35 * sin(phase * 0.5), 26 * sin(phase * 0.75))
                            try renderer.scene.pose(time: sampleTime, offset: offset, valid: true, now: frame.now)
                        }
                    }
                    if sway, let witness {
                        try renderer.scene.configure(witness.layout(frame.now * .pi / 4000))
                    }
                    frame.delta = close && i < 3 ? 500 : 1000 / 120
                    frame.limit = limit
                    frame.backdrop = backdrop
                    heap?.invalidateCounterRange(0..<5)
                    let begin = CACurrentMediaTime()
                    submitted = try renderer.render(frame, into: outputs[current], began: frameStart, timestamps: heap)
                    let sent = CACurrentMediaTime()
                    let elapsed = sent - begin
                    precondition(submitted != nil)
                    precondition(renderer.finishJoined == frame.joined)
                    if frame.adaptiveTemporal { precondition(submitted?.resolve == .temporal) }
                    if exerciseScaling && submitted?.resolve == .temporal && i % 10 < 7 {
                        precondition(submitted!.refining)
                    }
                    if i == 0 { print(title,"initial ms",Int((begin-setupStart+elapsed)*1000)) }
                    pending[frameStart] = (current, i, select || refresh, submitted!.committed)
                    peak = max(peak, pending.count)
                    if i >= cold { cpu.append(elapsed * 1000) }
                    if !paced {
                        waitForGPU(renderer)
                        collect()
                        if road { reflections.sample(outputs[current], frame: i) }
                        if let heap, i >= cold {
                            guard let bytes = try heap.resolveCounterRange(0..<5), bytes.count == 40, frequency > 0
                                else { throw LandscapeFailure.invalidFrame }
                            let stamps = bytes.withUnsafeBytes { raw in
                                (0..<5).map { raw.loadUnaligned(fromByteOffset: $0 * 8, as: UInt64.self) }
                            }
                            for j in passes.indices {
                                precondition(stamps[j] <= stamps[j+1] && stamps[j+1] < UInt64.max)
                                passes[j].append(Double(stamps[j+1] - stamps[j]) * 1000 / frequency)
                            }
                        }
                    }
                }
            }
            waitForGPU(renderer)
            collect()
            precondition(pending.isEmpty && frameTimes.count == cpu.count && cpu.count == repetitions - cold)
            if road { reflections.verify() }
            func stats(_ values: [Double]) -> String {
                let sorted = values.sorted()
                return String(format: "%.3f/%.3f", sorted[sorted.count/2], sorted[Int(Double(sorted.count)*0.95)])
            }
            if paced {
                print(title,"paced targets",peak,"missed ticks",missed,"submit to GPU start median/p95 ms",stats(waits))
            }
            if profiling {
                print(title, "GPU markers, uploads and mirror, main, scaling, finish median/p95 ms", passes.map(stats).joined(separator: " "))
            }
            if adoptedPages > 0 { print(title,"page adoptions",adoptedPages) }
            if !selections.isEmpty { print(title, "selection ms", stats(selections)) }
            if !refreshes.isEmpty { print(title, "refresh ms", stats(refreshes)) }
            if !changedFrames.isEmpty { print(title, "change to GPU completion ms", stats(changedFrames),changedFrames.count) }
            if adaptive {
                print(title, "adaptive frames per scale", scales.sorted { $0.key > $1.key }.map { "\($0.key)%=\($0.value)" }.joined(separator: " "), "changes", changes)
            }
            if !frameTimes.isEmpty {
                let late = frameTimes.filter { $0 > 1000.0 / 120 }.count
                print(title, "input to GPU completion median/p95 ms", stats(frameTimes),
                      "over 8.33 ms", late, "samples", frameTimes.count, "of", cpu.count)
            }
            let result = submitted!
            print(title, result.resolve.rawValue, "CPU",stats(cpu),"GPU",stats(gpu),
                  "draws", result.draws,"triangles",result.triangles,"MiB",startMemory >> 20,device.currentAllocatedSize >> 20)
            precondition(result.draws > 3 && result.triangles > 500)
            if env["NO_SHOTS"] == nil {
                evidence(texture, output: output.appendingPathComponent(title+".png"), limit: limit, backdrop: backdrop)
                if let witness {
                    try witness.capture()
                    evidence(witness.image, output: output.appendingPathComponent(title+"-eye.png"), limit: limit, backdrop: backdrop)
                }
            }
        }
    }

    static func main() {
        do { try run() }
        catch {
            FileHandle.standardError.write(Data("Scene check failed \(error)\n".utf8))
            exit(1)
        }
    }
}
