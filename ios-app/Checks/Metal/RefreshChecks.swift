import Foundation
import Metal
import QuartzCore
import Synchronization

private extension LandscapeBuilder {
    func holdEntry(_ entered: DispatchSemaphore, until release: DispatchSemaphore) {
        entered.signal()
        precondition(release.wait(timeout: .now() + 5) == .success)
    }
}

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
            let busy = try renderer.render(frame, into: outputs[0])
            precondition(busy == nil && renderer.metrics.inFlight == 3)
            precondition(assets.isDisjoint(with: renderer.scene.data.namedImages.keys))
            precondition(witness.sampler != nil)
        }
        drain(renderer)
        try renderer.set(json(samples["columns"]!))
        for _ in 0..<3 { try draw(renderer, frame, outputs[0]) }
        let occupied = renderer.auxiliarySurfaces.map(ObjectIdentifier.init)
        precondition(Set(occupied).count == 3)
        for _ in 0..<3 { try draw(renderer, frame, outputs[0]) }
        precondition(renderer.auxiliarySurfaces.map(ObjectIdentifier.init) == occupied)
        final class Atlas {
            weak var surface: LandscapeSurface?
            init(_ surface: LandscapeSurface) { self.surface = surface }
        }
        let atlases = renderer.auxiliarySurfaces.map(Atlas.init)
        try autoreleasepool {
            queue.waitForEvent(gate, value: 2)
            defer { gate.signaledValue = 2 }
            for index in 0..<2 {
                frame.now += 9
                guard try renderer.render(frame, into: outputs[index]) != nil else { throw LandscapeFailure.invalidFrame }
            }
            try renderer.set(json(samples["ribbon"]!))
            frame.now += 9
            guard try renderer.render(frame, into: outputs[2]) != nil else { throw LandscapeFailure.invalidFrame }
            precondition(renderer.auxiliarySurfaces.isEmpty)
            precondition(atlases.compactMap(\.surface).count == 2)
        }
        drain(renderer)
        let until = CACurrentMediaTime() + 1
        while atlases.contains(where: { $0.surface != nil }) && CACurrentMediaTime() < until {
            try await Task.sleep(for: .milliseconds(1))
        }
        precondition(atlases.allSatisfy { $0.surface == nil })
        print("One Alpine frame retired the idle storm texture, and both gated atlases lived until GPU completion")
        print("In-flight Deck asset retirement and three submissions across a refresh passed")
    }

    static func overlappedPictures(_ renderer: LandscapeRenderer, queue: any MTL4CommandQueue,
                                   descriptor: MTLTextureDescriptor, samples: [String: Any]) throws {
        guard let gate = queue.device.makeSharedEvent() else { throw LandscapeFailure.unavailable }
        let outputs = (0..<MetalFlights.capacity).map { _ in queue.device.makeTexture(descriptor: descriptor)! }
        let sizes: [(resolve: LandscapeResolve, ratio: Double)] = [
            (.native, 1), (.native, 0.68), (.spatial, 0.75), (.temporal, 0.75)
        ]
        try renderer.scene.configure(folded)
        var now = 52000.0
        var count = 0, uneven = 0, visible = 0
        for name in samples.keys.sorted() {
            try renderer.set(json(samples[name]!))
            try draw(renderer, LandscapeFrame(width: size.width, height: size.height, ratio: 0.5, hinge: 0.5), outputs[0])
            for (resolve, ratio) in sizes {
                var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: ratio, hinge: 0.5)
                frame.resolve = resolve
                frame.reset = true
                frame.limit = 1.6
                var inputs = [(state: String, frame: LandscapeFrame)]()
                let turn = gate.signaledValue + 1
                try autoreleasepool {
                    queue.waitForEvent(gate, value: turn)
                    defer { gate.signaledValue = turn }
                    for (index, output) in outputs.enumerated() {
                        now += 90
                        frame.now = now
                        frame.time = now / 1000
                        try renderer.scene.control(#"{"angle":\#(0.3 * Double(index - 1))}"#)
                        guard let state = try renderer.scene.capture() else { throw LandscapeFailure.invalidFrame }
                        inputs.append((state, frame))
                        guard let result = try renderer.render(frame, into: output), result.resolve == resolve
                            else { throw LandscapeFailure.invalidFrame }
                    }
                    precondition(renderer.metrics.inFlight == outputs.count)
                }
                drain(renderer)
                let together = outputs.map(pixels)
                guard Set(together).count == outputs.count else {
                    print("Overlap repeated a picture", name, resolve, ratio)
                    throw LandscapeFailure.invalidFrame
                }
                for (index, input) in inputs.enumerated() {
                    for _ in 0...MetalFlights.capacity {
                        try renderer.scene.restore(input.state)
                        try draw(renderer, input.frame, outputs[0])
                    }
                    let alone = pixels(outputs[0])
                    if together[index] != alone {
                        print("Overlap changed", name, resolve, ratio, "picture", index, delta(together[index], alone))
                        guard changedAreas(together[index], alone).isEmpty else { throw LandscapeFailure.invalidFrame }
                        uneven += 1
                    }
                    count += 1
                }
                if ratio == 1 { visible += try missingBlocksFound(in: together[0]) }
            }
        }
        print("Matched", count, "overlapping pictures with the same pictures drawn alone,",
              count - uneven, "of them bit for bit and", uneven, "without a changed area of", areaSide, "x", areaSide, "pixels")
        print("A missing block of", block, "x", block, "pixels is found in", visible, "of", samples.count * blockColumns * blockRows, "places")
    }

    static let block = 16
    static let blockColumns = size.width / block, blockRows = size.height / block

    static func missingBlocksFound(in picture: Data) throws -> Int {
        let inset = areaSide - 1
        let places = Set(changedAreas(picture, Data(count: picture.count)).compactMap { x, y in
            let column = x / block, row = y / block
            let inside = x % block >= inset && y % block >= inset && column < blockColumns && row < blockRows
            return inside ? row * blockColumns + column : nil
        })
        guard let place = places.sorted().dropFirst(places.count / 2).first else { throw LandscapeFailure.invalidFrame }
        var holed = picture, frayed = picture
        let row = size.width * 8
        for line in 0..<block {
            let start = (place / blockColumns * block + line) * row + place % blockColumns * block * 8
            holed.replaceSubrange(start..<(start + block * 8), with: Data(count: block * 8))
        }
        for line in stride(from: 0, to: size.height - 1, by: areaSide) {
            frayed.replaceSubrange((line * row)..<((line + 2) * row), with: Data(count: 2 * row))
        }
        precondition(!changedAreas(holed, picture).isEmpty && changedAreas(frayed, picture).isEmpty)
        return places.count
    }

    static let areaSide = block * 3 / 4

    static func changedAreas(_ first: Data, _ second: Data) -> [(x: Int, y: Int)] {
        var areas = [(x: Int, y: Int)]()
        var sides = [Int](repeating: 0, count: size.width + 1)
        first.withUnsafeBytes { one in
            second.withUnsafeBytes { other in
                let left = one.bindMemory(to: Float16.self), right = other.bindMemory(to: Float16.self)
                for y in 0..<size.height {
                    var corner = 0
                    for x in 0..<size.width {
                        let pixel = (y * size.width + x) * 4, above = sides[x + 1]
                        let changed = (pixel..<(pixel + 3)).contains {
                            let gap = abs(left[$0] - right[$0])
                            return gap > 0.02 || gap * 2 > max(left[$0], right[$0])
                        }
                        sides[x + 1] = changed ? min(sides[x], above, corner) + 1 : 0
                        corner = above
                        if sides[x + 1] >= areaSide { areas.append((x, y)) }
                    }
                }
            }
        }
        return areas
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

    nonisolated static func picks(_ scene: LandscapeScene) throws -> [String] {
        var results = [String]()
        for y in 1..<32 {
            for x in 1..<24 {
                results.append(try scene.point(x: Double(x) / 24, y: Double(y) / 32))
            }
        }
        return results
    }

    static func picks(_ first: LandscapeScene, _ second: LandscapeScene) throws -> (first: [String], second: [String]) {
        nonisolated(unsafe) let scenes = [first, second]
        let found = Mutex([Int: Result<[String], any Error>]())
        DispatchQueue.concurrentPerform(iterations: scenes.count) { index in
            let result = Result { try picks(scenes[index]) }
            found.withLock { $0[index] = result }
        }
        return try found.withLock { (try $0[0]!.get(), try $0[1]!.get()) }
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
                try draw(control, frame, texture)
                let expected = pixels(texture)
                let hits = try picks(renderer.scene, control.scene)
                if actual != expected || hits.first != hits.second {
                    print("Harbor", i, index, delta(actual, expected), "picks", zip(hits.first, hits.second).filter { $0 != $1 }.count)
                    throw LandscapeFailure.invalidFrame
                }
                samples += 1
            }
        }
        print("Harbor matched", samples, "frames including reveal, wrap, reversal, two tap flashes and filter,", 713 * samples, "picks")
    }

    static func refinement(_ renderer: LandscapeRenderer, _ sample: Any, _ texture: any MTLTexture) throws {
        try renderer.set(json(sample))
        var now = 2000.0
        for ratio in [0.76, 1.0, 0.76] {
            var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: ratio, hinge: 0.5)
            frame.delta = 1000 / (ratio == 1 ? 30.0 : 120.0)
            frame.resolve = .temporal
            frame.adaptiveTemporal = true
            for index in 0..<10 {
                now += frame.delta
                frame.now = now
                let began = CACurrentMediaTime()
                guard let result = try renderer.render(frame, into: texture, began: began)
                    else { throw LandscapeFailure.invalidFrame }
                drain(renderer)
                let stats = renderer.metrics
                let event = stats.completions(after: stats.gpuSamples - 1).first!
                precondition(event.began == began && result.committed >= began && event.gpuStart >= result.committed)
                precondition(result.resolve == .temporal && result.refining == (index < 7))
                if ratio == 1 { precondition(!result.changing) }
            }
        }
        for ratio in [0.56, 0.53, 0.56, 0.76] {
            var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: ratio, hinge: 0.5)
            frame.delta = 1000 / 30.0
            frame.resolve = .temporal
            frame.adaptiveTemporal = true
            for index in 0..<9 {
                now += frame.delta
                frame.now = now
                guard let result = try renderer.render(frame, into: texture) else { throw LandscapeFailure.invalidFrame }
                drain(renderer)
                precondition(result.resolve == (ratio < 0.6 ? .spatial : .temporal))
                precondition(!result.changing && result.refining == (ratio > 0.6 && index < 7))
            }
        }
        print("Variable temporal recovered from three spatial layouts without restarting motion")
        print("Adaptive temporal settled on 8 samples at each size without requesting fast cadence")
    }

    static func waitForEntry(_ renderer: LandscapeRenderer, since start: Double = CACurrentMediaTime(),
                             expectReady: Bool = true) async {
        guard let task = renderer.entryTask else { preconditionFailure("Missing scene build") }
        let timeout = DispatchWorkItem { preconditionFailure("Unfinished scene build") }
        DispatchQueue.main.asyncAfter(deadline: .now() + max(0, 5 - (CACurrentMediaTime() - start)), execute: timeout)
        defer { timeout.cancel() }
        await task.value
        precondition(renderer.entryReady == expectReady && CACurrentMediaTime() - start < 5)
    }

    static func busyEntrance(_ renderer: LandscapeRenderer, queue: any MTL4CommandQueue, descriptor: MTLTextureDescriptor,
                             sample: Any) async throws {
        let device = queue.device
        guard let gate = device.makeSharedEvent() else { throw LandscapeFailure.unavailable }
        let outputs = (0..<3).map { _ in device.makeTexture(descriptor: descriptor)! }
        var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.68, hinge: 0.5)
        frame.delta = 1000 / 120
        frame.now = 32000
        var chart = sample as! [String: Any]
        chart["reason"] = "filter"
        try renderer.navigate(json(chart))
        try draw(renderer, frame, outputs[0])
        for value in 1...2 {
            let original = ObjectIdentifier(renderer.scene)
            let inherited = renderer.scene.data.namedImages.filter { $0.key.contains("\"lime") }
            precondition(inherited.count == 2)
            chart["reason"] = "style"
            chart["finish"] = value == 1 ? "mechanical" : "cinematic"
            try renderer.navigate(json(chart))
            await waitForEntry(renderer)
            try autoreleasepool {
                queue.waitForEvent(gate, value: UInt64(value))
                defer { gate.signaledValue = UInt64(value) }
                for (index, progress) in [0.12, 0.2136, 0.2182].enumerated() {
                    frame.progress = progress
                    frame.now += 9
                    guard try renderer.render(frame, into: outputs[index]) != nil else { throw LandscapeFailure.invalidFrame }
                }
                precondition(renderer.scene.data.namedImages.keys.allSatisfy { inherited[$0] == nil })
                if value == 2 { renderer.restart() }
                frame.progress = value == 1 ? 0.221 : 0
                let blocked = try renderer.render(frame, into: outputs[0])
                precondition(blocked == nil && original == ObjectIdentifier(renderer.scene) && renderer.entryReady)
                for y in 1..<12 {
                    for x in 1..<10 {
                        let result = try renderer.point(x: Double(x)/10, y: Double(y)/12)
                        precondition(result == "null")
                    }
                }
            }
            drain(renderer)
            frame.now += 9
            try draw(renderer, frame, outputs[0])
            precondition(original != ObjectIdentifier(renderer.scene))
            for (key, image) in inherited {
                precondition(renderer.scene.data.namedImages[key]?.texture === image.texture)
            }
            let first = try picks(renderer.scene)
            precondition(first.allSatisfy { $0 == "null" })
            frame.progress = 1
            frame.now += 1500
            try draw(renderer, frame, outputs[1])
            let settled = try picks(renderer.scene)
            precondition(settled.contains { $0 != "null" })
        }
        print("Three occupied slots held the cut and Replay, missed taps and preserved both limestone maps")
        chart["reason"] = "style"
        chart["finish"] = "mechanical"
        try renderer.navigate(json(chart))
        frame.progress = 0.218
        frame.now += 300
        try draw(renderer, frame, outputs[0])
        final class Record {
            weak var image: MetalFinish.Exposure?
        }
        let recorded = Record()
        recorded.image = renderer.outgoing
        precondition(recorded.image != nil)
        try autoreleasepool {
            queue.waitForEvent(gate, value: 3)
            defer { gate.signaledValue = 3 }
            for (index, progress) in [0.222, 0.29, 0.31].enumerated() {
                if index == 2 {
                    chart["reason"] = "filter"
                    try renderer.navigate(json(chart))
                }
                frame.progress = progress
                frame.now += 40
                guard try renderer.render(frame, into: outputs[index]) != nil else { throw LandscapeFailure.invalidFrame }
                if index < 2 { precondition(renderer.outgoing === recorded.image) }
            }
            precondition(renderer.outgoing == nil && recorded.image != nil)
        }
        drain(renderer)
        let deadline = CACurrentMediaTime() + 1
        while recorded.image != nil && CACurrentMediaTime() < deadline { try await Task.sleep(for: .milliseconds(1)) }
        precondition(recorded.image == nil)
        print("A filter canceled the outgoing light immediately and both pending readers retained it through completion")
    }

    static func delayedEntrance(_ renderer: LandscapeRenderer, texture: any MTLTexture, samples: [String: Any]) async throws {
        enum Mode: CaseIterable { case normal, replay, redirect, cancelled, reduced }
        for (index, mode) in Mode.allCases.enumerated() {
            let geometry = """
            {"config":{"mode":"duo","widthMm":110.93,"heightMm":157.72,"angle":134,"hinge":0.5,"stripMm":1.57},
             "size":{"width":939,"height":1335,"top":157,"bottom":1148}}
            """
            func request(replay: Int) throws -> DisplayPlan {
                DisplayPlan(json: try json([
                    "version": 1, "layout": geometry, "resolution": "auto", "duration": 1500, "replay": replay,
                    "reduced": mode == .reduced, "fast": true, "live": true, "intro": true, "effects": true,
                    "cinematic": true, "hdr": true, "intensity": 0.8, "tracking": true, "dark": true
                ]))!
            }
            var plan = try request(replay: 1)
            var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.68,
                                           hinge: plan.hinge, gap: plan.gap)
            frame.now = 66000 + Double(index) * 3000
            frame.progress = 1
            frame.delta = 500
            frame.limit = 1.6
            frame.tracking = true
            func payload(_ key: String, _ reason: String) throws -> String {
                var chart = samples[key] as! [String: Any]
                chart["reason"] = reason
                return try json(chart)
            }
            try renderer.scene.configure(geometry)
            try renderer.navigate(payload("ring", "filter"))
            try renderer.scene.control(#"{"angle":0.53,"lift":0.17}"#)
            try renderer.scene.pose(time: frame.now, offset: SIMD3(22,-80,-170), valid: true, now: frame.now)
            try draw(renderer, frame, texture)
            let original = ObjectIdentifier(renderer.scene)
            let completed = renderer.metrics.completed
            let heldFrames = 0...11
            var clock = LandscapeClock()
            func tick() throws {
                frame.now += 50
                clock.advance(plan, now: frame.now, reset: false, pendingCut: renderer.pendingCut)
                frame.progress = clock.progress
                frame.delta = plan.reduced ? 500 : clock.delta
                frame.time = clock.clock
                try renderer.scene.pose(time: frame.now, offset: SIMD3(18,-60,-130), valid: true, now: frame.now)
                try draw(renderer, frame, texture)
            }
            let entered = DispatchSemaphore(value: 0)
            let release = DispatchSemaphore(value: 0)
            let blocker = Task.detached { [builder = renderer.builder] in
                await builder.holdEntry(entered, until: release)
            }
            precondition(entered.wait(timeout: .now() + 5) == .success)
            do {
                defer { release.signal() }
                try renderer.navigate(payload("stack", "exhibit"))
                for step in heldFrames {
                    if step == 2 {
                        if mode == .replay {
                            plan = try request(replay: 2)
                            renderer.restart()
                        }
                        if mode == .redirect { try renderer.navigate(payload("heat", "exhibit")) }
                        if mode == .cancelled { renderer.entryTask?.cancel() }
                    }
                    try tick()
                    let active = try renderer.scene.capture(departing: true)
                    guard active != nil, renderer.entryTask != nil, ObjectIdentifier(renderer.scene) == original else {
                        print("Lost pending scene at step", step, mode, "progress", frame.progress)
                        throw LandscapeFailure.invalidFrame
                    }
                }
            }
            precondition(renderer.metrics.completed == completed + heldFrames.count)
            await blocker.value
            await waitForEntry(renderer, expectReady: mode != .cancelled)
            try tick()
            precondition(renderer.entryTask == nil)
            precondition((ObjectIdentifier(renderer.scene) != original) == (mode != .cancelled))
            let pending = try renderer.scene.capture(departing: true)
            precondition(pending == nil)
            if mode == .reduced { precondition(frame.progress == 1) }
            frame.progress = 1
            frame.now += 1500
            try draw(renderer, frame, texture)
            precondition(renderer.outgoing == nil)
        }
        print("Late entrances kept rendering across replay, redirection, cancellation and reduced motion")
    }

    static func redirectedEntrance(_ renderer: LandscapeRenderer, texture: any MTLTexture,
                                   samples: [String: Any]) async throws {
        var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.68, hinge: 0.5)
        frame.delta = 1000 / 120
        frame.now = 42000
        for (kind, turn) in [("columns", 0.14), ("columns", 0.2182), ("heat", 0.2182)] {
            var current = samples[kind] as! [String: Any]
            current["reason"] = "filter"
            try renderer.navigate(json(current))
            frame.progress = 1
            for _ in 0..<2 {
                frame.now += 9
                try draw(renderer, frame, texture)
            }
            let original = ObjectIdentifier(renderer.scene)
            let shared = renderer.scene.data.namedImages.filter { $0.key.contains("\"lime") }
            precondition(shared.count == (kind == "heat" ? 2 : 0))
            var change = samples[kind == "heat" ? "heat" : "deck"] as! [String: Any]
            change["reason"] = kind == "heat" ? "style" : "exhibit"
            change["finish"] = "mechanical"
            try renderer.navigate(json(change))
            for t in [0.14, 0.2136, 0.2182] where t <= turn {
                frame.progress = t
                frame.now += 9
                try draw(renderer, frame, texture)
            }
            precondition(renderer.scene.data.namedImages.keys.allSatisfy { shared[$0] == nil })
            var final = samples["heat"] as! [String: Any]
            final["reason"] = change["reason"]
            final["finish"] = "cinematic"
            try renderer.navigate(json(final))
            await waitForEntry(renderer)
            frame.progress = 0.221
            frame.now += 9
            try draw(renderer, frame, texture)
            precondition(original != ObjectIdentifier(renderer.scene))
            let maps = renderer.scene.data.namedImages.filter { $0.key.contains("\"lime") }
            precondition(maps.count == 2)
            for (key, image) in shared { precondition(maps[key]?.texture === image.texture) }
            frame.progress = 1
            frame.now += 1200
            try draw(renderer, frame, texture)
            for (key, image) in maps { precondition(renderer.scene.data.namedImages[key]?.texture === image.texture) }
        }
        print("Three superseding entrances had both limestone maps at the cut and kept them through the reveal")
        for (name, reason, samplesAt) in [
            ("columns", "filter", [1.0]),
            ("skyline", "exhibit", [0.19, 0.218, 0.221])
        ] {
            var change = samples[name] as! [String: Any]
            change["reason"] = reason
            try renderer.navigate(json(change))
            for t in samplesAt {
                frame.progress = t
                frame.now += 9
                try draw(renderer, frame, texture)
            }
        }
        guard let field = renderer.outgoing else { throw LandscapeFailure.invalidFrame }
        var island = samples["ring"] as! [String: Any]
        island["reason"] = "exhibit"
        try renderer.navigate(json(island))
        for t in [0.0, 0.03, 0.10, 0.105, 0.16, 1] {
            frame.progress = t
            frame.now += 9
            try draw(renderer, frame, texture)
            if t < 1 {
                precondition(renderer.outgoing === field)
            } else {
                precondition(renderer.outgoing == nil)
            }
        }
        print("The first Skyline frame redirected to Crater Cove without flashing through the retained Prairie exposure")
        for (name, reason, steps) in [
            ("columns", "filter", [1.0]),
            ("skyline", "exhibit", [0.19, 0.218, 0.27265]),
            ("ring", "exhibit", [0.0, 0.044, 0.104]),
            ("heat", "exhibit", [0.0, 0.104, 0.105, 0.11, 0.13, 0.16]),
            ("deck", "style", [0.0, 0.104, 0.105, 0.11, 0.15, 1.0])
        ] {
            var destination = samples[name] as! [String: Any]
            destination["reason"] = reason
            try renderer.navigate(json(destination))
            for t in steps {
                frame.progress = t
                frame.now += 9
                let old = renderer.outgoing
                try draw(renderer, frame, texture)
                if t == 0.105 {
                    guard let mixed = renderer.outgoing else { throw LandscapeFailure.invalidFrame }
                    precondition(mixed !== old && mixed.fields.count == frame.regions.count)
                    for index in mixed.fields.indices where old?.fields.isEmpty == false {
                        precondition(mixed.fields[index] !== old?.fields[index])
                    }
                } else if t == 1 {
                    precondition(renderer.outgoing == nil)
                } else if name != "skyline" {
                    precondition(renderer.outgoing === old)
                }
            }
        }
        print("Partial Skyline light survived two redirects and slot reuse with separate fields per pane")
    }

    static let folded = """
    {"config":{"mode":"duo","widthMm":110.93,"heightMm":157.72,"angle":134.06,"hinge":0.5,
    "tabletop":true,"halfBendMm":3.1,"auto":true},"size":{"width":626,"height":890,"top":104,"bottom":748}}
    """

    static func overlappedRefreshes(_ renderer: LandscapeRenderer, control: LandscapeRenderer, texture: any MTLTexture,
                                    samples: [String: Any], changes: [String: Any], names: [String]) async throws {
        var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.68, hinge: 0.5)
        frame.progress = 1
        frame.now = 2000
        frame.delta = 1000 / 120
        frame.time = 4
        frame.tracking = true
        frame.limit = 1.6
        func advance(to progress: Double) throws {
            frame.progress = progress
            frame.now += 40
            frame.time = 4 + progress
            for view in [renderer, control] {
                try view.scene.pose(time: frame.now, offset: SIMD3(22,-80,-170), valid: true, now: frame.now)
            }
        }
        func step(_ progress: Double) throws {
            try advance(to: progress)
            for view in [renderer, control] { try draw(view, frame, texture) }
        }
        var count = 0
        func compare(_ label: String, _ progress: Double) throws {
            try advance(to: progress)
            try draw(renderer, frame, texture)
            let actual = pixels(texture)
            try draw(control, frame, texture)
            let expected = pixels(texture)
            let hits = try picks(renderer.scene, control.scene)
            guard actual == expected && hits.first == hits.second else {
                print("Mismatch", label, progress, delta(actual, expected), "hits", zip(hits.first, hits.second).filter { $0 != $1 }.count)
                throw LandscapeFailure.invalidFrame
            }
            count += 1
        }
        func refresh(_ name: String, _ label: String, at progress: Double) async throws {
            let json = try json(changes[name]!)
            guard let request = try renderer.preparation(json) else {
                print("No background build", label, progress)
                throw LandscapeFailure.invalidFrame
            }
            let next = try await renderer.builder.make(request)
            try step(progress)
            guard try renderer.activate(next) else {
                print("Not adopted", label, progress)
                throw LandscapeFailure.invalidFrame
            }
            try control.set(json)
        }
        for view in [renderer, control] {
            try view.scene.configure(folded)
            try view.set(json(samples[names.last!]!))
        }
        try step(1)
        for (index, name) in names.enumerated() {
            var arrival = samples[name] as! [String: Any]
            arrival["reason"] = "exhibit"
            arrival["direction"] = index % 2 == 0 ? 1 : -1
            for view in [renderer, control] { try view.set(json(arrival)) }
            for progress in [0, 0.14] { try step(progress) }
            let leaving = try renderer.preparation(json(changes[name]!))
            precondition(leaving == nil, "A departing scene has no steady state to hand over")
            let early = index % 2 == 0
            try step(early ? 0.221 : 0.28)
            try await refresh(name, name + " entrance", at: early ? 0.224 : 0.33)
            for progress in [early ? 0.23 : 0.36, 0.5, 0.86, 1] { try compare(name + " entrance", progress) }
            for view in [renderer, control] { try view.scene.control(#"{"inspect":true}"#) }
            frame.delta = 60
            for view in [renderer, control] { view.restart() }
            for progress in [0, 0.04, 0.08] { try step(progress) }
            try await refresh(name, name + " close-up replay", at: 0.12)
            for progress in [0.16, 0.4, 0.7] { try compare(name + " close-up replay", progress) }
            frame.delta = 500
            try compare(name + " close-up replay", 1)
            for view in [renderer, control] { try view.scene.control("{}") }
            try step(1)
            frame.delta = 1000 / 120
        }
        print("Refreshes during entrances and replays matched", count, "frames and", 713*count, "picks")
    }

    static func entrances(_ renderer: LandscapeRenderer, control: LandscapeRenderer, texture: any MTLTexture,
                          samples: [String: Any], names: [String]) async throws {
        var frame = try LandscapeFrame(width: size.width, height: size.height, ratio: 0.68, hinge: 0.5)
        frame.progress = 1
        frame.now = 2000
        frame.delta = 1000 / 120
        frame.time = 4
        frame.tracking = true
        frame.limit = 1.6
        for view in [renderer, control] {
            try view.scene.configure(folded)
            try view.scene.pose(time: frame.now, offset: SIMD3(22,-80,-170), valid: true, now: frame.now)
            try view.set(json(samples[names.last!]!))
            try draw(view, frame, texture)
        }
        var count = 0
        for (i, name) in names.enumerated() {
            var change = samples[name] as! [String: Any]
            change["reason"] = "exhibit"
            change["direction"] = i % 2 == 0 ? 1 : -1
            let payload = try json(change)
            if i == 2 {
                var skipped = samples[names[(i + 3) % names.count]] as! [String: Any]
                skipped["reason"] = "exhibit"
                skipped["direction"] = -1
                let superseded = try json(skipped)
                try renderer.navigate(superseded)
                try control.set(superseded)
                await waitForEntry(renderer)
            }
            let prior = ObjectIdentifier(renderer.scene)
            let start = CACurrentMediaTime()
            try renderer.navigate(payload)
            let launched = CACurrentMediaTime()
            try control.set(payload)
            let direct = "{\"angle\":0.53,\"lift\":0.17}"
            for view in [renderer, control] { try view.scene.control(direct) }
            for progress in [0.0, 0.14, 0.219, 0.221, 0.229, 0.248, 0.32, 0.86, 1] {
                frame.progress = progress
                frame.now += 100
                frame.time = progress * 1.5
                if progress == 0.221 {
                    await waitForEntry(renderer, since: start)
                }
                for view in [renderer, control] {
                    try view.scene.pose(time: frame.now, offset: SIMD3(22,-80,-170), valid: true, now: frame.now)
                }
                let before = CACurrentMediaTime()
                try draw(renderer, frame, texture)
                if progress == 0.221 {
                    precondition(prior != ObjectIdentifier(renderer.scene))
                    print(name, "dispatch", (launched-start)*1000, "cut plus GPU", (CACurrentMediaTime()-before)*1000)
                }
                let actual = pixels(texture)
                try draw(control, frame, texture)
                let expected = pixels(texture)
                let hits = try picks(renderer.scene, control.scene)
                guard actual == expected && hits.first == hits.second else {
                    print("Mismatch", name, progress, delta(actual, expected), "hits", zip(hits.first, hits.second).filter { $0 != $1 }.count)
                    throw LandscapeFailure.invalidFrame
                }
                count += 1
            }
        }
        print("Staged entrances matched", count, "frames and", 713*count, "picks")
    }

    static func timings() {
        var stats = MetalFlightSnapshot()
        var measurements = DisplayMetrics()
        var budget = DisplayBudget()
        var serial = DisplayBudget()
        func report(_ before: MetalFlightSnapshot) -> LandscapeReport {
            #if LANDSCAPE_LAB
            LandscapeReport(before: before, metrics: stats, result: nil, limit: 1, quality: 1,
                            pointID: nil, contact: nil, changing: true, clock: 0, progress: 1, cpu: 1,
                            resolvedDepthBytes: 0, directPacket: false, testPhases: .zero, extraCPU: 0,
                            extraDue: false, targetWork: 160, displayHz: 60, pendingWork: false, poseAge: nil, poseWait: nil,
                            horizon: 0, dispatch: 0, eyeTime: nil, eyeArrival: nil, target: 0, shown: [],
                            poseWaitDrawn: nil, deadline: 0, presentSlack: nil, hold: 0, drawCost: nil)
            #else
            LandscapeReport(before: before, metrics: stats, result: nil, limit: 1, quality: 1,
                            pointID: nil, contact: nil, changing: true, clock: 0, progress: 1, cpu: 1)
            #endif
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
        #if LANDSCAPE_LAB
        precondition(metrics["displayHz"] as? Int == 60 && metrics["targetWork"] as? Int == 160)
        #endif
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
        var policy = DisplayBudget()
        policy.configure(.temporal, fps: 120, after: 0, at: 1)
        policy.configure(.auto, fps: 120, after: stats.gpuSamples, at: 4)
        for t in [3.998, 3.999, 4.0, 3.997, 4.001] {
            stats.recordSubmission()
            stats.recordCompletion(start: t+0.001, end: t+0.013, error: nil, began: t)
        }
        policy.sample(stats, fps: 120, thermal: .nominal)
        precondition(policy.ratio == 1 && policy.measured == stats.gpuSamples)
        stats.recordSubmission()
        stats.recordCompletion(start: 4.02, end: 4.032, error: nil, began: 4.01)
        policy.sample(stats, fps: 120, thermal: .nominal)
        precondition(policy.ratio == 0.76)

        let sawtooth = [5.8, 6.0, 6.1, 6.2, 6.4, 6.8, 7.2, 7.4, 7.5, 7.6,
                        8.2, 8.8, 9.4, 10.2, 10.9, 11.6, 12.2, 12.6, 12.8, 5.9]
        var lateStats = MetalFlightSnapshot()
        var smoothStats = MetalFlightSnapshot()
        var delayed = DisplayBudget()
        var smooth = DisplayBudget()
        delayed.configure(.auto, fps: 60, after: 0, at: 10, presented: 0)
        smooth.configure(.auto, fps: 60, after: 0, at: 10, presented: 0)
        for _ in 0..<5 { lateStats.recordPresentation(0, target: 9.99, began: 9.95) }
        delayed.sample(lateStats, fps: 60, thermal: .nominal)
        precondition(delayed.ratio == 1 && delayed.delivered == 5)
        for batch in 0..<16 {
            for j in 0..<10 {
                let index = batch * 10 + j
                let began = 10.0 + Double(index) / 60.0
                let gpu = sawtooth[index % 20]
                let start = began + 0.0034
                let end = start + gpu / 1000.0
                let target = began + 1.0 / 30.0
                lateStats.recordSubmission()
                lateStats.recordCompletion(start: start, end: end, error: nil, began: began)
                smoothStats.recordSubmission()
                smoothStats.recordCompletion(start: start, end: end, error: nil, began: began)
                if index % 20 == 19 {
                    let time = (index / 20) % 2 == 0 ? 0.0 : target + 0.0167
                    lateStats.recordPresentation(time, target: target, began: began)
                } else {
                    lateStats.recordPresentation(target + 0.0001, target: target, began: began)
                }
                smoothStats.recordPresentation(target + 0.0001, target: target, began: began)
            }
            delayed.sample(lateStats, fps: 60, thermal: .nominal)
            delayed.sample(lateStats, fps: 60, thermal: .nominal)
            smooth.sample(smoothStats, fps: 60, thermal: .nominal)
        }
        precondition(smooth.ratio == 1 && delayed.ratio == 0.92)

        var interleavedStats = MetalFlightSnapshot()
        var interleaved = DisplayBudget()
        for n in 1...3 {
            let began = 1.0 + Double(n) * 0.016
            interleavedStats.recordSubmission()
            interleavedStats.recordCompletion(start: began + 0.003, end: began + 0.021, error: nil, began: began)
            interleavedStats.recordPresentation(began + 0.033, target: began + 0.033, began: began)
        }
        interleaved.sample(interleavedStats, fps: 60, thermal: .nominal)
        precondition(interleaved.ratio == 0.84)
        for n in 4...166 {
            let began = 1.0 + Double(n) * 0.016
            interleavedStats.recordSubmission()
            interleavedStats.recordCompletion(start: began + 0.003, end: began + (n < 52 ? 0.014 : 0.012), error: nil, began: began)
            interleavedStats.recordPresentation(began + 0.033, target: began + 0.033, began: began)
            interleaved.sample(interleavedStats, fps: 60, thermal: .nominal)
        }
        precondition(interleaved.ratio == 0.84)
        for j in 0..<10 {
            let n = 167 + j
            let began = 1.0 + Double(n) * 0.016
            interleavedStats.recordSubmission()
            interleavedStats.recordCompletion(start: began + 0.003, end: began + 0.012, error: nil, began: began)
            interleavedStats.recordPresentation(j == 1 ? 0 : began + 0.033, target: began + 0.033, began: began)
        }
        interleaved.sample(interleavedStats, fps: 60, thermal: .nominal)
        precondition(interleaved.ratio == 0.84)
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
        if ProcessInfo.processInfo.environment["ENTRANCES"] == "1" {
            let control = try LandscapeRenderer(device: device, library: library, resources: root, samples: renderer.samples)
            try await entrances(renderer, control: control, texture: texture, samples: samples, names: names)
            try await busyEntrance(renderer, queue: queue, descriptor: descriptor, sample: samples["heat"]!)
            try await redirectedEntrance(renderer, texture: texture, samples: samples)
            try await delayedEntrance(renderer, texture: texture, samples: samples)
            return
        }
        if ProcessInfo.processInfo.environment["REFRESHES"] == "1" {
            let control = try LandscapeRenderer(device: device, library: library, resources: root, samples: renderer.samples)
            try await overlappedRefreshes(renderer, control: control, texture: texture, samples: samples,
                                          changes: changes[0], names: names)
            return
        }
        if ProcessInfo.processInfo.environment["REFINEMENT"] == "1" {
            try refinement(renderer, samples["skyline"]!, texture)
            return
        }
        if ProcessInfo.processInfo.environment["PAGES"] == "1" {
            let control = try LandscapeRenderer(device: device, library: library, resources: root, samples: renderer.samples)
            try pages(renderer, control: control, texture: texture, initial: samples["beams"]!, update: changes[0]["beams"]!)
            return
        }
        if ProcessInfo.processInfo.environment["OVERLAP"] == "1" {
            try await overlap(renderer, queue: queue, descriptor: descriptor, samples: samples, changes: changes[0])
            try overlappedPictures(renderer, queue: queue, descriptor: descriptor, samples: samples.filter { names.contains($0.key) })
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
                guard try renderer.render(frame, into: texture, began: start) != nil else { throw LandscapeFailure.invalidFrame }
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
