import Foundation
import Metal
import QuartzCore

@main
@MainActor
enum RefreshChecks {
    static let size = (width: 1878, height: 2670)
    static let layout = """
    {"config":{"mode":"duo","widthMm":110.93,"heightMm":157.72,"angle":105,"hinge":0.5},
     "size":{"width":939,"height":1335,"top":157,"bottom":1148}}
    """

    static func json(_ value: Any) throws -> String {
        String(decoding: try JSONSerialization.data(withJSONObject: value, options: .sortedKeys), as: UTF8.self)
    }

    static func draw(_ renderer: LandscapeRenderer, _ input: LandscapeFrame, _ output: any MTLTexture) throws {
        guard try renderer.render(input, into: output) != nil else { throw LandscapeFailure.invalidFrame }
        drain(renderer)
    }

    static func drain(_ renderer: LandscapeRenderer) {
        let start = CACurrentMediaTime()
        while renderer.metrics.inFlight > 0 && CACurrentMediaTime() - start < 10 {
            Thread.sleep(forTimeInterval: 0.0002)
        }
        precondition(renderer.metrics.inFlight == 0 && renderer.metrics.failed == 0)
    }

    static func overlap(_ renderer: LandscapeRenderer, queue: any MTL4CommandQueue, descriptor: MTLTextureDescriptor,
                        samples: [String: Any], changes: [String: Any]) async throws {
        let device = queue.device
        let outputs = (0..<3).map { _ in device.makeTexture(descriptor: descriptor)! }
        var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.76, hinge: 0.5)
        frame.delta = 500
        frame.now = 2000
        try renderer.set(json(samples["deck"]!))
        try draw(renderer, frame, outputs[0])
        guard let refresh = try renderer.preparation(json(changes["deck"]!)),
              let gate = device.makeSharedEvent() else { throw LandscapeFailure.unavailable }
        let next = try await renderer.builder.make(refresh)
        guard try renderer.activate(next) else { throw LandscapeFailure.invalidFrame }
        try draw(renderer, frame, outputs[0])
        let assets = refresh.images.filter { $0.contains("\"grain\"") || $0.contains("\"asphalt\"") }
        precondition(assets.count == 2)
        final class Witness { weak var sampler: (any MTLSamplerState)? }
        let witness = Witness()
        witness.sampler = renderer.scene.data.namedImages[assets.first!]!.sampler
        let columns = try json(samples["columns"]!)
        try autoreleasepool {
            queue.waitForEvent(gate, value: 1)
            defer { gate.signaledValue = 1 }
            for index in outputs.indices {
                if index == 1 { try renderer.set(columns) }
                frame.now += 9
                guard try renderer.render(frame, into: outputs[index]) != nil else { throw LandscapeFailure.invalidFrame }
            }
            precondition(renderer.metrics.inFlight == 3)
            precondition(assets.isDisjoint(with: renderer.scene.data.namedImages.keys))
            precondition(witness.sampler != nil)
        }
        drain(renderer)
        print("In-flight Deck asset retirement and three submissions across a refresh passed")
    }

    static func pixels(_ image: any MTLTexture) -> Data {
        var bytes = Data(count: image.width * image.height * 8)
        bytes.withUnsafeMutableBytes {
            image.getBytes($0.baseAddress!, bytesPerRow: image.width * 8,
                           from: MTLRegionMake2D(0, 0, image.width, image.height), mipmapLevel: 0)
        }
        return bytes
    }

    static func delta(_ a: Data, _ b: Data) -> String {
        var pixels = 0, peak: Float = 0, x = 0, y = 0
        var bytes = 0
        a.withUnsafeBytes { first in
            b.withUnsafeBytes { second in
                let left = first.bindMemory(to: UInt16.self)
                let right = second.bindMemory(to: UInt16.self)
                for i in stride(from: 0, to: left.count, by: 4) {
                    var changed = false
                    for j in i..<(i + 4) where left[j] != right[j] {
                        let bits = left[j] ^ right[j]
                        bytes += (bits & 255 == 0 ? 0 : 1) + (bits >> 8 == 0 ? 0 : 1)
                        changed = true
                        let d = abs(Float(Float16(bitPattern: left[j])) - Float(Float16(bitPattern: right[j])))
                        if d > peak {
                            x = i / 4 % size.width
                            y = i / 4 / size.width
                            peak = d
                        }
                    }
                    if changed { pixels += 1 }
                }
            }
        }
        return "\(bytes) bytes \(pixels) pixels peak \(peak) at \(x),\(y)"
    }

    static func picks(_ scene: LandscapeScene) throws -> [String] {
        var results = [String]()
        for y in 1..<32 {
            for x in 1..<24 {
                results.append(try scene.point(x: Double(x) / 24, y: Double(y) / 32))
            }
        }
        return results
    }

    static func tap(_ scene: LandscapeScene, id: String, time: Double) throws -> String {
        for y in 1..<32 {
            for x in 1..<24 {
                let u = Double(x) / 24, v = Double(y) / 32
                let hit = try scene.point(x: u, y: v)
                guard hit != "null", let object = try JSONSerialization.jsonObject(with: Data(hit.utf8)) as? [String: Any],
                      object["id"] as? String == id, let point = object["point"] else { continue }
                return try json(["flash": ["x": u, "y": v, "hit": ["point": point], "time": time, "progress": 0.28] as [String: Any]])
            }
        }
        throw LandscapeFailure.invalidFrame
    }

    static func pages(_ renderer: LandscapeRenderer, control: LandscapeRenderer, texture: any MTLTexture,
                      initial: Any, update: Any) throws {
        try control.scene.configure(layout)
        var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.76, hinge: 0.5)
        frame.now = 110
        frame.time = 12.54
        frame.limit = 1.6
        frame.reset = true
        var samples = 0
        for source in [initial, update] {
            var payload = source as! [String: Any]
            let chart = payload["chart"] as! [String: Any]
            let ids = (chart["items"] as! [[String: Any]]).map { $0["id"] as! String }
            precondition(ids.count == 10)
            payload["selected"] = ids[8]
            payload["reason"] = samples == 0 ? "refresh" : "filter"
            let full = try json(payload)
            try renderer.set(full)
            try control.scene.set(full)
            try renderer.scene.control("{}")
            try control.scene.control("{}")
            precondition(!renderer.pageReady)
            frame.progress = 0.23
            let start = CACurrentMediaTime()
            repeat {
                try draw(renderer, frame, texture)
            } while !renderer.pageReady && CACurrentMediaTime() - start < 10
            precondition(renderer.pageReady)
            try draw(control, frame, texture)
            for (i, index) in [9, 0, 9, 8, 7, 9, 0].enumerated() {
                if i >= 5 {
                    if i == 6 {
                        try renderer.scene.control("{}")
                        try control.scene.control("{}")
                        try draw(renderer, frame, texture)
                        try draw(control, frame, texture)
                        frame.time += 0.6
                        frame.now += 600
                    }
                    let direct = try tap(renderer.scene, id: ids[i == 5 ? 7 : 9], time: frame.now)
                    try renderer.scene.control(direct)
                    try control.scene.control(direct)
                    try draw(renderer, frame, texture)
                    try draw(control, frame, texture)
                }
                let request = try json(["selected": ids[index], "reason": "selection", "direction": i < 2 ? 1 : -1])
                let adopted = try renderer.set(request)
                precondition(adopted == (index != 7))
                try control.scene.set(request)
                frame.time += 0.12
                frame.now += 120
                frame.progress = min(1, frame.progress + 0.28)
                try draw(renderer, frame, texture)
                let actual = pixels(texture)
                let hits = try picks(renderer.scene)
                try draw(control, frame, texture)
                let expected = pixels(texture)
                let referenceHits = try picks(control.scene)
                if actual != expected || hits != referenceHits {
                    print("Harbor", i, index, delta(actual, expected), "picks", zip(hits, referenceHits).filter { $0 != $1 }.count)
                    throw LandscapeFailure.invalidFrame
                }
                samples += 1
            }
        }
        print("Harbor matched", samples, "frames including reveal, wrap, reversal, two tap flashes and filter,", 713 * samples, "picks")
    }

    static func timings() {
        var stats = MetalFlightSnapshot()
        var measurements = DisplayMetrics()
        var budget = DisplayBudget()
        var serial = DisplayBudget()
        func report(_ before: MetalFlightSnapshot) -> LandscapeReport {
            LandscapeReport(before: before, metrics: stats, result: nil, limit: 1, quality: 1,
                            pointID: nil, contact: nil, changing: true, clock: 0, progress: 1, cpu: 1)
        }
        for i in 0..<10 {
            let before = stats
            let origin = 1 + Double(i) * 0.07
            for n in [2,1,0,5,4,3,6] {
                let end = origin + Double(n + 1) * 0.01
                let gpu = n == 0 ? 12.0 : 6.0
                stats.recordSubmission()
                stats.recordCompletion(start: end - gpu / 1000, end: end, error: nil, began: end - (gpu + 2) / 1000)
                stats.recordPresentation(end)
                serial.sample(stats.gpuSamples, gpu, frameMs: gpu + 2, fps: 120, thermal: .nominal)
            }
            budget.sample(stats, fps: 120, thermal: .nominal)
            budget.sample(stats, fps: 120, thermal: .nominal)
            precondition(budget.ratio == serial.ratio && budget.measured == 7 * (i + 1))
            precondition(measurements.collect(report(before), force: false, now: origin) == nil)
        }
        let metrics = measurements.collect(report(stats), force: true, now: 1.7)!
        precondition(abs(metrics["gpu"] as! Double - 12) < 0.001)
        precondition(abs(metrics["render"] as! Double - 14) < 0.001)
        precondition(abs(metrics["interval"] as! Double - 10) < 0.001)
        precondition(abs(metrics["fps"] as! Double - 100) < 0.001)
        for n in 1...3 {
            stats.recordSubmission()
            stats.recordCompletion(start: 3 - Double(n) / 50, end: 3.012 - Double(n) / 50, error: nil)
        }
        budget.sample(stats, fps: 120, thermal: .nominal)
        precondition(budget.measured == 73 && budget.ratio < 1)
        precondition(stats.completions(after: 0).count == 16 && stats.presentations(after: 0).count == 16)
        precondition(stats.completions(after: 73).isEmpty)
        let next = measurements.collect(report(stats), force: true, now: 2.6)!
        precondition(next["render"] == nil && next["interval"] == nil)
        print("Grouped timing, p95, presentation order and adaptive resolution passed")
    }

    static func main() async throws {
        timings()
        let root = URL(filePath: CommandLine.arguments[1], directoryHint: .isDirectory)
        let device = MTLCreateSystemDefaultDevice()!
        let library = try device.makeLibrary(URL: root.appendingPathComponent("default.metallib"))
        let queue = device.makeMTL4CommandQueue()!
        let renderer = try LandscapeRenderer(device: device, library: library, resources: root,
                                             samples: Int(ProcessInfo.processInfo.environment["MSAA"] ?? "") ?? 4, queue: queue)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: size.width,
                                                                 height: size.height, mipmapped: false)
        descriptor.storageMode = .shared
        descriptor.usage = [.renderTarget, .shaderRead]
        let texture = device.makeTexture(descriptor: descriptor)!
        let data = try Data(contentsOf: root.appendingPathComponent("tour.json"))
        let fixtures = try JSONSerialization.jsonObject(with: data) as! [String: Any]
        let samples = fixtures["samples"] as! [String: Any]
        let changes = fixtures["updates"] as! [[String: Any]]
        let names = CommandLine.arguments.count > 2 ? Array(CommandLine.arguments.dropFirst(2)) : samples.keys.sorted()
        let controls = Int(ProcessInfo.processInfo.environment["CONTROLS"] ?? "") ?? 0
        let grading = ProcessInfo.processInfo.environment["GRADING"] != "0"
        let compare = ProcessInfo.processInfo.environment["PARITY"] == "1"
        let close = ProcessInfo.processInfo.environment["CLOSE"] == "1"
        let repeats = Int(ProcessInfo.processInfo.environment["REPEATS"] ?? "") ?? changes.count
        let rest = Int(ProcessInfo.processInfo.environment["BETWEEN"] ?? "") ?? 30
        precondition(repeats > 0 && rest >= 0)
        try renderer.scene.configure(layout)
        if ProcessInfo.processInfo.environment["PAGES"] == "1" {
            let control = try LandscapeRenderer(device: device, library: library, resources: root, samples: renderer.samples)
            try pages(renderer, control: control, texture: texture, initial: samples["beams"]!, update: changes[0]["beams"]!)
            return
        }
        if ProcessInfo.processInfo.environment["OVERLAP"] == "1" {
            try await overlap(renderer, queue: queue, descriptor: descriptor, samples: samples, changes: changes[0])
            return
        }
        var failures = 0
        for title in names {
            print("Loading", title)
            var frames = [Double](), builds = [Double](), swaps = [Double](), totals = [Double]()
            var budget = DisplayBudget(after: renderer.metrics.gpuSamples)
            var changedCPU = [Double](), changedGPU = [Double](), changedWait = [Double](), changedScales = [Double]()
            var activeFrames = [Double](), steadyFrames = [Double]()
            var n = 0
            var peak = 0
            var matched = 0, reused = 0
            try renderer.set(json(samples[title]!))
            try renderer.scene.recenter()
            try renderer.scene.control(close ? #"{"inspect":true}"# : #"{"angle":0.08}"#)
            func advance(_ next: LandscapeScene? = nil) throws -> LandscapeFrame {
                let start = CACurrentMediaTime()
                let stats = renderer.metrics
                budget.sample(stats, fps: 120, thermal: .nominal)
                var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: budget.ratio, hinge: 0.5)
                frame.now = 100 + Double(n) * 1000 / 120
                frame.delta = n == 0 ? 500 : 1000.0 / 120
                frame.time = 12.54 + Double(n) / 120
                frame.tracking = true
                frame.limit = 1.6
                frame.cinematic = grading
                frame.effects = grading
                if let next {
                    guard try renderer.activate(next) else { throw LandscapeFailure.invalidFrame }
                    swaps.append((CACurrentMediaTime() - start) * 1000)
                    frame.reset = true
                    frame.delta = 0
                } else if n.isMultiple(of: 2) {
                    let t = Double(n) * .pi / 480
                    try renderer.scene.pose(time: frame.now - 18,
                                            offset: SIMD3(62 * sin(t), 35 * sin(t * 0.5), 26 * sin(t * 0.75)),
                                            valid: true, now: frame.now)
                }
                guard try renderer.render(frame, into: texture) != nil else { throw LandscapeFailure.invalidFrame }
                let submitted = CACurrentMediaTime()
                drain(renderer)
                let metrics = renderer.metrics
                if next != nil {
                    changedCPU.append((submitted - start) * 1000)
                    changedGPU.append(metrics.gpuMilliseconds)
                    changedWait.append((metrics.gpuStartTime - submitted) * 1000)
                    changedScales.append(budget.ratio)
                }
                let elapsed = (metrics.gpuEndTime - start) * 1000
                precondition(elapsed > 0)
                if next != nil { totals.append(elapsed) }
                if n >= 120 { frames.append(elapsed) }
                peak = max(peak, device.currentAllocatedSize)
                n += 1
                return frame
            }
            for _ in 0..<120 { _ = try autoreleasepool { try advance() } }
            for index in 0..<repeats {
                let json = try json(changes[index % changes.count][title]!)
                let begin = CACurrentMediaTime()
                guard let request = try renderer.preparation(json) else { throw LandscapeFailure.invalidFrame }
                var available: LandscapeScene?
                var failure: (any Error)?
                let task = Task(priority: .utility) { @MainActor in
                    do { available = try await renderer.builder.make(request) }
                    catch { failure = error }
                }
                let before = n
                let first = frames.count
                while available == nil && failure == nil && CACurrentMediaTime() - begin < 10 {
                    _ = try autoreleasepool { try advance() }
                    await Task.yield()
                }
                activeFrames.append(contentsOf: frames[first...])
                if let failure { throw failure }
                guard let prepared = available else { throw LandscapeFailure.unavailable }
                await task.value
                guard n > before else { throw LandscapeFailure.unavailable }
                builds.append((CACurrentMediaTime() - begin) * 1000)
                try autoreleasepool {
                    let state = try renderer.scene.capture()!
                    let assets = renderer.scene.data.namedImages
                    let input = try advance(prepared)
                    for (key, asset) in renderer.scene.data.namedImages {
                        guard request.images.contains(key), let original = assets[key] else { continue }
                        precondition(asset.texture === original.texture && asset.sampler === original.sampler)
                        reused += 1
                    }
                    if compare {
                        let changed = pixels(texture)
                        let hits = try picks(renderer.scene)
                        try renderer.scene.restore(state)
                        try draw(renderer, input, texture)
                        let control = pixels(texture)
                        for counter in 0..<controls {
                            try renderer.scene.restore(state)
                            try draw(renderer, input, texture)
                            print(title, counter + 2, "unchanged", delta(changed, pixels(texture)))
                        }
                        try renderer.set(json)
                        try renderer.scene.restore(state)
                        try draw(renderer, input, texture)
                        let base = pixels(texture)
                        let expected = try picks(renderer.scene)
                        if base != changed || hits != expected {
                            let gap = delta(base, changed)
                            let misses = zip(hits, expected).filter { $0 != $1 }.count
                            print(title, index, gap, "pick differences", misses, "repeated", delta(changed, control))
                        } else {
                            matched += 1
                        }
                    }
                }
                let stable = frames.count
                for _ in 0..<rest { _ = try autoreleasepool { try advance() } }
                steadyFrames.append(contentsOf: frames[stable...])
            }
            func report(_ values: [Double]) -> String {
                let sorted = values.sorted()
                return String(format: "%.2f/%.2f", sorted[values.count/2], sorted[values.count*95/100])
            }
            if !steadyFrames.isEmpty {
                print(title, "while building ms", report(activeFrames), "after refresh ms", report(steadyFrames))
            }
            print(title, "changed CPU ms", report(changedCPU), "GPU ms", report(changedGPU),
                  "submission to GPU start ms", report(changedWait), "scale", report(changedScales))
            print(title, "background ms", report(builds), "adopt ms", report(swaps), "full changed frame ms", report(totals),
                  "all frames ms", report(frames), "miss", frames.filter { $0 > 1000.0 / 120 }.count, "of", frames.count,
                  "MiB", peak >> 20, "matched", matched, "reused", reused)
            if compare { failures += repeats - matched }
        }
        if failures > 0 { exit(1) }
    }
}
