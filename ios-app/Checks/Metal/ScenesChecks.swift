import CoreGraphics
import Foundation
import ImageIO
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

    static func evidence(_ image: any MTLTexture, output: URL, limit: Float) {
        let w = image.width
        let h = image.height
        let count = w * h
        var half = [UInt16](repeating: 0, count: 4 * count)
        half.withUnsafeMutableBytes {
            image.getBytes($0.baseAddress!, bytesPerRow: w * 8, from: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0)
        }
        var pixels = Data(count: count * 4)
        var low = 255, high = 0, covered = 0, peak: Float = 0, valid = true
        pixels.withUnsafeMutableBytes { bytes in
            let p = bytes.bindMemory(to: UInt8.self)
            for i in 0..<count {
                let index = i * 4
                for c in 0..<3 {
                    let value = half[index+c]
                    p[index+c] = codes[Int(value)]
                    let sample = Float(Float16(bitPattern: value))
                    valid = valid && sample.isFinite
                    peak = max(peak, sample)
                }
                p[index+3] = 255
                let average = (Int(p[index])+Int(p[index+1])+Int(p[index+2])) / 3
                low = min(low, average)
                high = max(high, average)
                if Float16(bitPattern: half[index+3]) > 0.96 { covered += 1 }
            }
        }
        print(output.lastPathComponent,"lit",covered,"range",low,high,"linear peak",peak)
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

    struct Reel: Decodable {
        struct Shot: Decodable {
            let kind: String
            let clock: Double
            let turn: Double
            let detail: Bool?
            let spread: Bool?
            let select: Int?
            let tap: Double?
        }
        let seconds: Int
        let scenes: [Shot]
    }

    static func export(_ reel: Reel, rate: Int, renderer: LandscapeRenderer, samples: [String:Any],
                       texture: any MTLTexture, input: LandscapeFrame, witness: FoldedWitness?) throws {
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
                    let inspect = shot.detail == true && time >= 3.24 && time < 6.58
                    let spread = shot.spread == true ? ease((time - 4.1) / 0.8) * ease((7.42 - time) / 0.78) : 0
                    try renderer.scene.control(#"{"angle":\#(orbit),"inspect":\#(inspect),"spread":\#(spread)}"#)
                    if let witness {
                        try renderer.scene.configure(witness.layout(frame.now * .pi / 4000))
                    }
                    let result = try renderer.render(frame, into: texture)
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
    }

    static func run() throws {
        let env = ProcessInfo.processInfo.environment
        let resources = URL(filePath: CommandLine.arguments[1], directoryHint: .isDirectory)
        let output = URL(filePath: CommandLine.arguments[2], directoryHint: .isDirectory)
        let device = MTLCreateSystemDefaultDevice()!
        let library = try device.makeLibrary(URL: resources.appendingPathComponent("default.metallib"))
        let started = CACurrentMediaTime()
        let renderer = try LandscapeRenderer(device: device, library: library, resources: resources, samples: Int(env["MSAA"] ?? "") ?? 4)
        if env["REEL"] == nil {
            print("Device", device.name, "loaded in", CACurrentMediaTime() - started, "capabilities", renderer.capabilities)
        }
        let eyeSide = Int(env["EYE"] ?? "")
        let sway = env["SWAY"] == "1"
        let entrance = env["ENTRANCE"] == "1"
        let adaptive = env["AUTO"] == "1"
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
        let selectionInterval = Int(env["SELECT"] ?? "") ?? 0
        let refreshInterval = Int(env["REFRESH"] ?? "") ?? 0
        let tracking = env["TRACKING"] == "1"
        if tracking && (sway || env["NO_SHOTS"] == nil) { throw LandscapeFailure.invalidFrame }
        let exerciseScaling = env["RESIZE"] == "1"
        if adaptive && (method != .native || exerciseScaling) { throw LandscapeFailure.invalidFrame }
        let limit = Float(env["HDR"] ?? "") ?? 1
        let input = try LandscapeFrame(width: width, height: height, ratio: ratio, hinge: folded ? 0.5 : nil)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: width, height: height, mipmapped: false)
        descriptor.storageMode = .shared
        descriptor.usage = eyeSide == nil ? .renderTarget : [.renderTarget, .shaderRead]
        let texture = device.makeTexture(descriptor: descriptor)!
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
        for title in tasks {
            let startMemory = device.currentAllocatedSize
            let selection = try JSONSerialization.data(withJSONObject: samples[title]!)
            let chart = (samples[title] as! [String: Any])["chart"] as! [String: Any]
            let ids = (chart["items"] as! [[String: Any]]).map { $0["id"] as! String }
            var adoptedPages = 0
            var selections = [Double](), changedFrames = [Double](), refreshes = [Double]()
            if tracking { try renderer.scene.recenter() }
            let setupStart = CACurrentMediaTime()
            try renderer.set(String(decoding: selection, as: UTF8.self))
            try renderer.scene.control(close ? #"{"inspect":true}"# : "{}")
            var cpu = [Double](), gpu = [Double](), frameTimes = [Double]()
            var budget = DisplayBudget(after: renderer.metrics.gpuSamples)
            var scales = [Int: Int]()
            var changes = 0
            var submitted: LandscapeResult?
            for i in 0..<repetitions {
                try autoreleasepool {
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
                    let begin = CACurrentMediaTime()
                    submitted = try renderer.render(frame, into: texture)
                    let elapsed = CACurrentMediaTime() - begin
                    precondition(submitted != nil)
                    if exerciseScaling && submitted?.resolve == .temporal && i % 10 < 7 {
                        precondition(submitted!.changing)
                    }
                    waitForGPU(renderer)
                    if i == 0 { print(title,"initial ms",Int((begin-setupStart+elapsed)*1000)) }
                    if i >= min(5, repetitions-1) {
                        cpu.append(elapsed * 1000)
                        let metrics = renderer.metrics
                        gpu.append(metrics.gpuMilliseconds)
                        if metrics.gpuEndTime >= frameStart && metrics.gpuEndTime <= CACurrentMediaTime() {
                            let duration = (metrics.gpuEndTime-frameStart) * 1000
                            if select || refresh { changedFrames.append(duration) }
                            frameTimes.append(duration)
                        }
                    }
                }
            }
            func stats(_ values: [Double]) -> String {
                let sorted = values.sorted()
                return String(format: "%.3f/%.3f", sorted[sorted.count/2], sorted[Int(Double(sorted.count)*0.95)])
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
                evidence(texture, output: output.appendingPathComponent(title+".png"), limit: limit)
                if let witness {
                    try witness.capture()
                    evidence(witness.image, output: output.appendingPathComponent(title+"-eye.png"), limit: limit)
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
