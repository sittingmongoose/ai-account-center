import Foundation
import JavaScriptCore
import Metal

@main
struct BindingChecks {
    static let rowFormat = #"{"width":128,"height":1,"channels":4,"srgb":false,"flip":false,"mips":false,"linear":true,"repeatX":false,"repeatY":false,"repeatZ":false,"anisotropy":1}"#
    static let fixedFormat = #"{"width":128,"height":2,"channels":4,"srgb":false,"flip":false,"mips":false,"linear":true,"repeatX":false,"repeatY":false,"repeatZ":false,"anisotropy":1}"#

    struct Dice {
        private var state: UInt64

        init(seed: UInt64) {
            state = seed
        }

        mutating func next(below bound: Int) -> Int {
            state = state &* 6364136223846793005 &+ 1442695040888963407
            return Int((state >> 33) % UInt64(bound))
        }
    }

    final class Scene {
        let data: LandscapeData
        private let context: JSContext
        private(set) var source = [Int: [UInt8]]()
        private(set) var writes = [Int: Int]()

        init(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
            data = try LandscapeData(device: device, pipelines: LandscapePipelines(device: device, library: library),
                                     resources: resources)
            context = JSContext()!
            data.install(in: context)
        }

        func bind(_ script: String) throws {
            context.evaluateScript(script)
            precondition(context.exception == nil)
            try data.check()
        }

        func write(_ id: Int, extent: Int, bytes: [UInt8], slot: Int) throws {
            data.slot = slot
            try bind("__aacBind(1,\(id),'\(extent)',new Uint8Array([\(bytes.map(String.init).joined(separator: ","))]))")
            source[id] = bytes
            writes[id, default: 0] += 1
        }

        func remove(_ id: Int) throws {
            try bind("__aacBind(0,\(id),'',null)")
            source[id] = nil
            writes[id] = nil
        }

        func row(_ id: Int, value: Int) throws {
            try bind("__aacBind(2,\(id),'\(BindingChecks.rowFormat)',new Uint8Array(512).fill(\(value)))")
        }

        func resolve(_ id: Int, in flight: MetalFlight) throws -> LandscapeBufferVersion {
            let version = try data.buffer(id, flight: flight)
            let expected = source[id]!
            precondition(version.length == expected.count && version.buffer.length == version.length)
            precondition(version.address == version.buffer.gpuAddress)
            precondition(UnsafeRawBufferPointer(start: version.contents, count: version.length).elementsEqual(expected))
            return version
        }
    }

    struct Held {
        let flight: MetalFlight
        let bytes: [(LandscapeBufferVersion, [UInt8])]

        func unchanged() -> Bool {
            bytes.allSatisfy { version, copy in
                UnsafeRawBufferPointer(start: version.contents, count: version.length).elementsEqual(copy)
            }
        }
    }

    struct Record {
        let offset: Int
        let draw: Int
        let textures: Range<Int>
    }

    static func declared(_ previous: [UInt8]?, count: Int, extent: Int, fill: UInt8) -> [UInt8] {
        guard let previous, previous.count == count, extent != 0, extent > -count, extent < count else {
            return [UInt8](repeating: fill, count: count)
        }
        var next = previous
        let range = extent > 0 ? 0..<extent : (count + extent)..<count
        for index in range { next[index] = fill }
        return next
    }

    static func filled(_ value: UInt8, _ count: Int) -> [UInt8] {
        [UInt8](repeating: value, count: count)
    }

    static func expect(_ failure: String, line: UInt = #line, _ body: () throws -> Void) {
        do {
            try body()
        } catch {
            precondition("\(error)" == failure, "expected \(failure), got \(error)", line: line)
            return
        }
        preconditionFailure("expected \(failure), got success", line: line)
    }

    static func checkStreamsAgainstModel(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
        let scenes = try [Scene(device, library, resources), Scene(device, library, resources)]
        let flights = try MetalFlights(device: device)
        var order = Dice(seed: 0x5EED_4115)
        var open = [Held]()
        let lengths = [96, 160, 256]
        for step in 1...2400 {
            if open.count == MetalFlights.capacity || (!open.isEmpty && order.next(below: 3) == 0) {
                let finished = open.remove(at: order.next(below: open.count))
                precondition(finished.unchanged())
                flights.abort(finished.flight)
            }
            guard let flight = try flights.begin() else { preconditionFailure() }
            let scene = scenes[order.next(below: scenes.count)]
            for id in 1...4 where order.next(below: 3) != 0 {
                if scene.source[id] != nil, order.next(below: 29) == 0 {
                    try scene.remove(id)
                    continue
                }
                let previous = scene.source[id]
                let count = order.next(below: 7) == 0 ? lengths[order.next(below: lengths.count)]
                    : previous?.count ?? lengths[0]
                let extents = [0, 8, 24, -8, -24, count, -count, count + 4]
                let extent = extents[order.next(below: extents.count)]
                let bytes = declared(previous, count: count, extent: extent, fill: UInt8(truncatingIfNeeded: step))
                try scene.write(id, extent: extent, bytes: bytes, slot: flight.slot)
            }
            for held in open { precondition(held.unchanged()) }
            var resolved = [(LandscapeBufferVersion, [UInt8])]()
            for id in scene.source.keys.sorted() {
                let first = try scene.resolve(id, in: flight)
                let again = try scene.resolve(id, in: flight)
                precondition(first.address == again.address)
                precondition(flight.residency.containsAllocation(first.buffer) == (scene.writes[id]! > 1))
                resolved.append((first, scene.source[id]!))
            }
            open.append(Held(flight: flight, bytes: resolved))
        }
        for held in open {
            precondition(held.unchanged())
            flights.abort(held.flight)
        }
    }

    static func checkResidencyFollowsWrites(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let flights = try MetalFlights(device: device)
        let flight = try flights.begin()!
        try scene.write(7, extent: 0, bytes: filled(1, 64), slot: flight.slot)
        try scene.write(7, extent: 0, bytes: filled(2, 64), slot: flight.slot)
        let before = try scene.resolve(7, in: flight)
        precondition(flight.residency.containsAllocation(before.buffer))
        try scene.write(7, extent: 0, bytes: filled(3, 128), slot: flight.slot)
        let after = try scene.resolve(7, in: flight)
        precondition(after.address != before.address)
        precondition(flight.residency.containsAllocation(after.buffer))
        flights.abort(flight)
    }

    static func checkStreamCopiesOnlyChangedBytes(_ device: any MTLDevice, _ library: any MTLLibrary,
                                                  _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let flights = try MetalFlights(device: device)
        let count = 64
        var slots = [Int]()
        for value in [UInt8(1), 2, 2, 2] {
            let flight = try flights.begin()!
            slots.append(flight.slot)
            if value != 2 || slots.count == 2 {
                try scene.write(9, extent: 0, bytes: filled(value, count), slot: flight.slot)
            }
            _ = try scene.resolve(9, in: flight)
            flights.abort(flight)
        }
        precondition(Set(slots).count == MetalFlights.capacity)
        let flight = try flights.begin()!
        precondition(flight.slot == slots[1])
        var undeclared = filled(9, count)
        for index in 0..<8 { undeclared[index] = 5 }
        try scene.write(9, extent: 8, bytes: undeclared, slot: flight.slot)
        let version = try scene.data.buffer(9, flight: flight)
        let written = UnsafeRawBufferPointer(start: version.contents, count: version.length)
        precondition(written[0..<8].allSatisfy { $0 == 5 })
        precondition(written[8...].allSatisfy { $0 == 2 })
        flights.abort(flight)
    }

    static func checkSyncCopiesOnlyPendingBytes(_ device: any MTLDevice, _ library: any MTLLibrary,
                                                _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let flights = try MetalFlights(device: device)
        let count = 64
        let marker = 60
        var writer = 0
        for value in [UInt8(1), 2] {
            let flight = try flights.begin()!
            writer = flight.slot
            try scene.write(9, extent: 0, bytes: filled(value, count), slot: flight.slot)
            _ = try scene.resolve(9, in: flight)
            flights.abort(flight)
        }
        var planted = [Int: UInt8]()
        while planted.count < MetalFlights.capacity - 1 {
            let flight = try flights.begin()!
            precondition(flight.slot != writer)
            let version = try scene.resolve(9, in: flight)
            let stamp = UInt8(70 + flight.slot)
            version.contents.storeBytes(of: stamp, toByteOffset: marker, as: UInt8.self)
            planted[flight.slot] = stamp
            flights.abort(flight)
        }
        let flight = try flights.begin()!
        precondition(flight.slot == writer)
        let partial = (0..<count).map { $0 < 8 ? UInt8(5) : 2 }
        try scene.write(9, extent: 8, bytes: partial, slot: flight.slot)
        _ = try scene.resolve(9, in: flight)
        flights.abort(flight)
        for _ in planted {
            let reader = try flights.begin()!
            let synced = try scene.data.buffer(9, flight: reader)
            let bytes = UnsafeRawBufferPointer(start: synced.contents, count: synced.length)
            for index in 0..<count {
                let expected = index == marker ? planted[reader.slot]! : partial[index]
                precondition(bytes[index] == expected)
            }
            flights.abort(reader)
        }
        let whole = try flights.begin()!
        precondition(whole.slot == writer)
        try scene.write(9, extent: 0, bytes: filled(3, count), slot: whole.slot)
        flights.abort(whole)
        for _ in planted {
            let reader = try flights.begin()!
            _ = try scene.resolve(9, in: reader)
            flights.abort(reader)
        }
    }

    static func checkSerialsSpanRings(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let first = try MetalFlights(device: device)
        let second = try MetalFlights(device: device)
        let a = try first.begin()!
        try scene.write(4, extent: 0, bytes: filled(1, 32), slot: a.slot)
        try scene.write(4, extent: 0, bytes: filled(2, 32), slot: a.slot)
        try scene.row(5, value: 3)
        let inA = try scene.resolve(4, in: a)
        let row = try scene.data.image(5, flight: a).texture
        precondition(a.residency.containsAllocation(inA.buffer) && a.residency.containsAllocation(row))
        let b = try second.begin()!
        precondition(b.slot == a.slot && b.serial != a.serial)
        let inB = try scene.resolve(4, in: b)
        precondition(inB.address == inA.address)
        precondition(b.residency.containsAllocation(inB.buffer))
        let rowInB = try scene.data.image(5, flight: b).texture
        precondition(rowInB === row && b.residency.containsAllocation(row))
        first.abort(a)
        second.abort(b)
    }

    static func checkStableResidencyFollowsTables(_ device: any MTLDevice, _ library: any MTLLibrary,
                                                  _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let flights = try MetalFlights(device: device)
        let flight = try flights.begin()!
        try scene.write(1, extent: 0, bytes: filled(1, 48), slot: flight.slot)
        let shared = try scene.resolve(1, in: flight)
        var stable = try scene.data.stableAllocations()
        precondition(stable.containsAllocation(shared.buffer) && !flight.residency.containsAllocation(shared.buffer))
        try scene.write(1, extent: 0, bytes: filled(2, 48), slot: flight.slot)
        let dynamic = try scene.resolve(1, in: flight)
        stable = try scene.data.stableAllocations()
        precondition(!stable.containsAllocation(shared.buffer) && !stable.containsAllocation(dynamic.buffer))
        precondition(flight.residency.containsAllocation(dynamic.buffer))
        try scene.write(2, extent: 0, bytes: filled(3, 48), slot: flight.slot)
        let other = try scene.resolve(2, in: flight)
        stable = try scene.data.stableAllocations()
        precondition(stable.containsAllocation(other.buffer))
        try scene.remove(2)
        stable = try scene.data.stableAllocations()
        precondition(!stable.containsAllocation(other.buffer))
        try scene.bind("__aacBind(2,30,'\(fixedFormat)',new Uint8Array(1024).fill(9))")
        let fixed = try scene.data.image(30, flight: flight)
        stable = try scene.data.stableAllocations()
        precondition(!fixed.perFrame && stable.containsAllocation(fixed.texture))
        precondition(!flight.residency.containsAllocation(fixed.texture))
        try scene.row(31, value: 4)
        let row = try scene.data.image(31, flight: flight)
        stable = try scene.data.stableAllocations()
        precondition(row.perFrame && !stable.containsAllocation(row.texture))
        precondition(flight.residency.containsAllocation(row.texture))
        try scene.remove(30)
        stable = try scene.data.stableAllocations()
        precondition(!stable.containsAllocation(fixed.texture))
        let style = try firstStyle(resources)
        let attributes = (style["attributes"] as! [[String: Any]]).count
        for input in 0..<attributes { try scene.write(60 + input, extent: 0, bytes: filled(1, 64), slot: flight.slot) }
        try describe(scene, id: 40, style: style, buffers: (0..<attributes).map { 60 + $0 }, index: 0)
        let state = try scene.data.draw(40).pipeline.state
        stable = try scene.data.stableAllocations()
        precondition(stable.containsAllocation(state))
        try scene.remove(40)
        stable = try scene.data.stableAllocations()
        precondition(!stable.containsAllocation(state))
        flights.abort(flight)
    }

    static func checkBoundPixelView(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let flights = try MetalFlights(device: device)
        let flight = try flights.begin()!
        defer { flights.abort(flight) }
        try scene.bind("""
        {
            const source = new Uint8Array(519).fill(249);
            const view = source.subarray(3, 515);
            for (let i = 0; i < view.length; i++) view[i] = (i * 13 + 7) % 251;
            __aacBind(2, 39, '\(rowFormat)', view);
            source.fill(89);
        }
        """)
        let image = try scene.data.image(39, flight: flight)
        precondition(MetalMaps.rowWritable(image.texture))
        var actual = [UInt8](repeating: 0, count: 512)
        actual.withUnsafeMutableBytes { bytes in
            image.texture.getBytes(bytes.baseAddress!, bytesPerRow: bytes.count,
                                   from: MTLRegionMake2D(0, 0, 128, 1), mipmapLevel: 0)
        }
        for (i, value) in actual.enumerated() { precondition(value == UInt8((i * 13 + 7) % 251)) }
    }

    static func checkRowImagesJoinEveryFlight(_ device: any MTLDevice, _ library: any MTLLibrary,
                                              _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let flights = try MetalFlights(device: device)
        let first = try flights.begin()!
        try scene.row(50, value: 1)
        let texture = try scene.data.image(50, flight: first).texture
        precondition(first.residency.containsAllocation(texture))
        let second = try flights.begin()!
        precondition(!second.residency.containsAllocation(texture))
        let again = try scene.data.image(50, flight: second).texture
        precondition(again === texture && second.residency.containsAllocation(texture))
        flights.abort(first)
        try scene.remove(50)
        try scene.row(51, value: 2)
        let held = try scene.data.image(51, flight: second).texture
        precondition(held !== texture)
        try scene.remove(51)
        flights.abort(second)
        let third = try flights.begin()!
        try scene.row(52, value: 3)
        let reused = try scene.data.image(52, flight: third).texture
        precondition(reused === texture || reused === held)
        precondition(third.residency.containsAllocation(reused))
        flights.abort(third)
    }

    static func checkTableShadow(_ device: any MTLDevice) throws {
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: 4, height: 4, mipmapped: false)
        let textures = (0..<2).map { _ in device.makeTexture(descriptor: descriptor)! }
        let sampling = MTLSamplerDescriptor()
        sampling.supportArgumentBuffers = true
        let nearest = device.makeSamplerState(descriptor: sampling)!
        sampling.minFilter = .linear
        sampling.magFilter = .linear
        let linear = device.makeSamplerState(descriptor: sampling)!
        var shadow = LandscapeTableShadow()
        for index in 0..<32 { precondition(shadow.replacesAddress(UInt64(index) &* 0x100, at: index)) }
        for index in 0..<32 { precondition(!shadow.replacesAddress(UInt64(index) &* 0x100, at: index)) }
        precondition(shadow.replacesAddress(.max, at: 1) && !shadow.replacesAddress(.max, at: 1))
        precondition(shadow.replacesAddress(0, at: 0) == false && shadow.replacesAddress(0x40, at: 0))
        precondition(shadow.replacesAddress(0x40, at: 2) && !shadow.replacesAddress(0x40, at: 0))
        var fresh = LandscapeTableShadow()
        precondition(fresh.replacesAddress(.max, at: 1) && fresh.replacesAddress(0, at: 0))
        let a = LandscapeTextureBinding(texture: textures[0], sampler: nearest)
        let b = LandscapeTextureBinding(texture: textures[1], sampler: nearest)
        let c = LandscapeTextureBinding(texture: textures[1], sampler: linear)
        for index in 0..<16 { precondition(!shadow.holdsImage(0, at: index) && !shadow.holdsImage(.max, at: index)) }
        var replaced = shadow.replaces(a, image: 0, at: 3)
        precondition(replaced.texture && replaced.sampler)
        precondition(shadow.holdsImage(0, at: 3) && !shadow.holdsImage(0, at: 4) && !shadow.holdsImage(7, at: 3))
        replaced = shadow.replaces(b, image: 7, at: 3)
        precondition(replaced.texture && !replaced.sampler)
        precondition(shadow.holdsImage(7, at: 3) && !shadow.holdsImage(0, at: 3))
        replaced = shadow.replaces(c, image: 8, at: 3)
        precondition(!replaced.texture && replaced.sampler)
        replaced = shadow.replaces(c, image: 9, at: 3)
        precondition(!replaced.texture && !replaced.sampler && shadow.holdsImage(9, at: 3))
        replaced = shadow.replaces(c, image: 9, at: 4)
        precondition(replaced.texture && replaced.sampler)
        replaced = shadow.replaces(a, image: .max, at: 15)
        precondition(replaced.texture && replaced.sampler && shadow.holdsImage(.max, at: 15) && !shadow.holdsImage(.max, at: 14))
        replaced = shadow.replaces(a, image: 1, at: 0)
        precondition(replaced.texture && replaced.sampler && shadow.holdsImage(1, at: 0) && shadow.holdsImage(9, at: 3))
        precondition(!fresh.holdsImage(9, at: 3))
        replaced = fresh.replaces(c, image: 9, at: 3)
        precondition(replaced.texture && replaced.sampler)
    }

    static func checkBoundsAtOwners(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        try scene.write(1, extent: 0, bytes: filled(1, 16), slot: 0)
        do {
            try scene.write(1, extent: 0, bytes: filled(2, 16), slot: MetalFlights.capacity)
            preconditionFailure()
        } catch LandscapeFailure.invalidFrame {}
        let neighbor = try Scene(device, library, resources)
        try neighbor.write(1, extent: 0, bytes: filled(1, 16), slot: 0)
        try neighbor.write(1, extent: 0, bytes: filled(2, 16), slot: MetalFlights.capacity - 1)
        let empty = UnsafeRawBufferPointer(start: nil, count: 0)
        do {
            _ = try LandscapeStream(device: device, bytes: empty)
            preconditionFailure()
        } catch LandscapeFailure.vertexData {}
        let stream = try filled(1, 16).withUnsafeBytes { try LandscapeStream(device: device, bytes: $0) }
        do {
            try stream.write(empty, declared: "", slot: 0)
            preconditionFailure()
        } catch LandscapeFailure.vertexData {}
        filled(3, 16).withUnsafeBytes { whole in
            let addressed = UnsafeRawBufferPointer(rebasing: whole[0..<0])
            precondition(addressed.baseAddress != nil && addressed.isEmpty)
            expect("vertexData") { _ = try LandscapeStream(device: device, bytes: addressed) }
            expect("vertexData") { try stream.write(addressed, declared: "", slot: 0) }
        }
        try filled(2, 16).withUnsafeBytes { bytes in
            do {
                try stream.write(bytes, declared: "", slot: -1)
                preconditionFailure()
            } catch LandscapeFailure.invalidFrame {}
            try stream.write(bytes, declared: "", slot: 0)
        }
        let style = try firstStyle(resources)
        let inputs = style["attributes"] as! [[String: Any]]
        let buffers = (0..<inputs.count).map { 20 + $0 }
        for location in [-1, Int.max, LandscapeSlot.bufferBindings - 1] {
            var moved = inputs
            moved[0]["location"] = location
            var shifted = style
            shifted["attributes"] = moved
            let rejected = try Scene(device, library, resources)
            expect("vertexLayout") { try describe(rejected, id: 21, style: shifted, buffers: buffers, index: 0) }
        }
        let beyondTextures = try Scene(device, library, resources)
        expect("vertexLayout") {
            try describe(beyondTextures, id: 21, style: style, buffers: buffers, index: 0, slots: [LandscapeSlot.textureBindings])
        }
        let accepted = try Scene(device, library, resources)
        try describe(accepted, id: 21, style: style, buffers: buffers, index: 0, slots: [LandscapeSlot.textureBindings - 1])
        let draw = try accepted.data.draw(21)
        precondition(draw.textures == [LandscapeSlot.textureBindings - 1])
        precondition(draw.attributes.allSatisfy { $0.slot < LandscapeSlot.bufferBindings })
    }

    static func firstStyle(_ resources: URL) throws -> [String: Any] {
        let styles = try JSONSerialization.jsonObject(with: Data(contentsOf: resources.appendingPathComponent("AACStyles.json")))
        guard let first = (styles as? [[String: Any]])?.first else { throw LandscapeFailure.vertexLayout }
        return first
    }

    static func describe(_ scene: Scene, id: Int, style: [String: Any], buffers: [Int], index: Int,
                         slots: [Int] = []) throws {
        let description: [String: Any] = ["style": style, "buffers": buffers, "index": index,
                                          "indexBytes": index == 0 ? 0 : 2, "slots": slots, "bytes": 0]
        let text = String(decoding: try JSONSerialization.data(withJSONObject: description), as: UTF8.self)
        let literal = String(decoding: try JSONEncoder().encode(text), as: UTF8.self)
        try scene.bind("__aacBind(3,\(id),\(literal),null)")
    }

    static func checkDrawInputsFollowStreams(_ device: any MTLDevice, _ library: any MTLLibrary,
                                             _ resources: URL) throws {
        let scene = try Scene(device, library, resources)
        let style = try firstStyle(resources)
        let attributes = (style["attributes"] as! [[String: Any]]).count
        let buffers = (0..<attributes).map { 70 + $0 }
        for id in buffers { try scene.write(id, extent: 0, bytes: filled(UInt8(id), 64), slot: 0) }
        try describe(scene, id: 80, style: style, buffers: buffers, index: 90)
        let draw = try scene.data.draw(80)
        let flights = try MetalFlights(device: device)
        let flight = try flights.begin()!
        weak var removed: LandscapeStream?
        do {
            let first = try scene.data.inputs(of: draw)
            precondition(first.attributes.count == attributes && first.index == nil)
            for (input, id) in zip(first.attributes, buffers) {
                let version = try scene.data.buffer(id, flight: flight)
                precondition(input.stream.latest.address == version.address)
            }
            let repeated = try scene.data.inputs(of: draw)
            precondition(zip(repeated.attributes, first.attributes).allSatisfy { $0.stream === $1.stream })
            try scene.write(90, extent: 0, bytes: filled(1, 12), slot: 0)
            let indexed = try scene.data.inputs(of: draw)
            let indices = try scene.data.buffer(90, flight: flight)
            precondition(indexed.index?.latest.address == indices.address)
            removed = indexed.attributes[0].stream
        }
        precondition(removed != nil)
        try scene.remove(buffers[0])
        precondition(removed == nil)
        do {
            _ = try scene.data.inputs(of: draw)
            preconditionFailure()
        } catch LandscapeFailure.vertexData {}
        try scene.write(buffers[0], extent: 0, bytes: filled(9, 64), slot: 0)
        let replaced = try scene.data.inputs(of: draw)
        let readded = try scene.data.buffer(buffers[0], flight: flight)
        precondition(replaced.attributes[0].stream.latest.address == readded.address)
        flights.abort(flight)
    }

    static func checkSurfacePassesAndSlots(_ device: any MTLDevice) throws {
        let slot = try LandscapeSlot(device: device, samples: 4)
        let flights = try MetalFlights(device: device)
        let flight = try flights.begin()!
        let scene = try slot.target(flight, width: 64, height: 48, pass: .scene)
        precondition(scene.width == 64 && scene.height == 48 && scene.requestedSamples == 4 && scene.multisample != nil)
        precondition(scene.transientDepth.storageMode == .memoryless && scene.transientDepth.pixelFormat == .depth32Float)
        precondition(scene.storedDepth == nil && scene.resolvedDepthBytes == 0)
        precondition(flight.residency.containsAllocation(scene.color))
        precondition(!flight.residency.containsAllocation(scene.transientDepth))
        let msaa = scene.multisample!
        for (readable, samples) in [(scene.readableDepth, 1), (msaa.readableDepth, 4)] {
            precondition(readable.pixelFormat == .r32Float && readable.storageMode == .memoryless)
            precondition(readable.sampleCount == samples && readable.width == 64 && readable.height == 48)
            precondition(readable.textureType == (samples > 1 ? MTLTextureType.type2DMultisample : .type2D))
            precondition(!flight.residency.containsAllocation(readable))
        }
        _ = try scene.pass(antialias: false, preserveDepth: false)
        _ = try scene.pass(antialias: true, preserveDepth: false)
        precondition(scene.storedDepth == nil && scene.resolvedDepthBytes == 0)
        var passes = Set<ObjectIdentifier>()
        for antialias in [false, true] {
            for preserveDepth in [false, true] {
                let pass = try scene.pass(antialias: antialias, preserveDepth: preserveDepth)
                let again = try scene.pass(antialias: antialias, preserveDepth: preserveDepth)
                precondition(pass === again)
                precondition(passes.insert(ObjectIdentifier(pass)).inserted)
                let stored = scene.storedDepth
                let color: MTLRenderPassColorAttachmentDescriptor = pass.colorAttachments[0]
                let depth: MTLRenderPassDepthAttachmentDescriptor = pass.depthAttachment
                precondition(color.loadAction == .clear && depth.loadAction == .clear && depth.clearDepth == 1)
                let readable: MTLRenderPassColorAttachmentDescriptor = pass.colorAttachments[1]
                precondition(readable.texture === (antialias ? msaa.readableDepth : scene.readableDepth))
                precondition(readable.loadAction == .clear && readable.clearColor.red == 1)
                precondition(readable.storeAction == .dontCare && readable.resolveTexture == nil)
                if antialias, let samples = scene.multisample {
                    precondition(color.texture === samples.color && color.storeAction == .multisampleResolve)
                    precondition(color.resolveTexture === scene.color && depth.texture === samples.depth)
                    if preserveDepth {
                        precondition(stored != nil && depth.storeAction == .multisampleResolve && depth.resolveTexture === stored)
                        precondition(depth.depthResolveFilter == .min)
                    } else {
                        precondition(depth.storeAction == .dontCare && depth.resolveTexture == nil)
                    }
                } else {
                    precondition(color.texture === scene.color && color.storeAction == .store && color.resolveTexture == nil)
                    precondition(depth.texture === (preserveDepth ? stored : Optional(scene.transientDepth)))
                    precondition(depth.storeAction == (preserveDepth ? .store : .dontCare))
                }
            }
        }
        guard let stored = scene.storedDepth else { preconditionFailure() }
        precondition(stored.storageMode == .private && stored.pixelFormat == .depth32Float && stored.sampleCount == 1)
        precondition(stored.width == 64 && stored.height == 48 && stored.usage.contains([.renderTarget, .shaderRead]))
        precondition(scene.resolvedDepthBytes == stored.allocatedSize && scene.resolvedDepthBytes > 0)
        let preservedDepth = try scene.depth(preserving: true)
        let unpreservedDepth = try scene.depth(preserving: false)
        precondition(preservedDepth === stored && unpreservedDepth === scene.transientDepth)
        precondition(!flight.residency.containsAllocation(stored))
        let preserving = try slot.target(flight, width: 64, height: 48, pass: .scene, preserveDepth: true)
        precondition(preserving === scene && scene.storedDepth === stored && flight.residency.containsAllocation(stored))
        let other = try flights.begin()!
        let plain = try slot.target(other, width: 64, height: 48, pass: .scene)
        precondition(plain === scene && scene.storedDepth === stored)
        precondition(!other.residency.containsAllocation(stored) && !other.residency.containsAllocation(scene.transientDepth))
        flights.abort(other)
        let same = try slot.target(flight, width: 64, height: 48, pass: .scene)
        precondition(same === scene)
        let wider = try slot.target(flight, width: 80, height: 48, pass: .scene)
        let taller = try slot.target(flight, width: 80, height: 60, pass: .scene)
        precondition(wider !== scene && taller !== wider && taller.width == 80 && taller.height == 60)
        precondition(taller.storedDepth == nil && !flight.residency.containsAllocation(taller.transientDepth))
        let reflection = try slot.target(flight, width: 32, height: 20, pass: .reflection)
        precondition(slot.auxiliary === reflection && reflection.requestedSamples == 4 && reflection.storedDepth == nil)
        precondition(reflection.transientDepth.storageMode == .memoryless && !flight.residency.containsAllocation(reflection.transientDepth))
        let storm = try slot.target(flight, width: 32, height: 20, pass: .storm)
        precondition(storm !== reflection && storm.requestedSamples == 1 && storm.multisample == nil)
        precondition(reflection.multisample?.readableDepth.sampleCount == 4 && storm.readableDepth.sampleCount == 1)
        precondition(storm.readableDepth.width == 32 && storm.readableDepth.height == 20)
        let stormPass = try storm.pass(antialias: false, preserveDepth: false)
        precondition(stormPass.colorAttachments[1].texture === storm.readableDepth && storm.storedDepth == nil)
        let reused = try slot.target(flight, width: 32, height: 20, pass: .storm)
        precondition(reused === storm)
        slot.preserve(storm.color)
        let unaffected = try slot.target(flight, width: 80, height: 60, pass: .scene)
        precondition(unaffected === taller)
        slot.preserve(taller.color)
        let fresh = try slot.target(flight, width: 80, height: 60, pass: .scene)
        precondition(fresh !== taller && fresh.color !== taller.color)
        flights.abort(flight)
        let next = try flights.begin()!
        weak var retired: LandscapeSurface?
        do {
            let mirror = try slot.target(next, width: 24, height: 15, pass: .reflection)
            retired = mirror
        }
        slot.discardAuxiliary()
        precondition(slot.auxiliary == nil && retired != nil)
        flights.abort(next)
        precondition(retired == nil)
        let kept = try flights.begin()!
        let stays = try slot.target(kept, width: 24, height: 15, pass: .reflection)
        flights.abort(kept)
        precondition(slot.auxiliary === stays)
    }

    static func checkDeferredResolveUpdatesStableResidency(_ device: any MTLDevice, _ library: any MTLLibrary,
                                                           _ resources: URL) throws {
        let named = #"{"name":"grain","channels":1,"srgb":false,"flip":false,"repeatX":true,"repeatY":true,"repeatZ":false,"mips":false,"linear":true,"anisotropy":1}"#
        let donor = try Scene(device, library, resources)
        try donor.bind("__aacBind(2,5,'\(named)',null)")
        precondition(donor.data.namedImages.isEmpty)
        donor.data.submitted()
        let assets = donor.data.namedImages
        guard let image = assets[named] else { preconditionFailure() }
        let heir = try Scene(device, library, resources)
        try heir.data.reusing([named]) { try heir.bind("__aacBind(2,7,'\(named)',null)") }
        let before = try heir.data.stableAllocations()
        precondition(!before.containsAllocation(image.texture))
        let flights = try MetalFlights(device: device)
        let flight = try flights.begin()!
        expect("missingImage") { _ = try heir.data.image(7, flight: flight) }
        precondition(!heir.data.resolve(using: [:]))
        let unresolved = try heir.data.stableAllocations()
        precondition(unresolved === before)
        precondition(heir.data.resolve(using: assets))
        let after = try heir.data.stableAllocations()
        precondition(after !== before && after.containsAllocation(image.texture))
        let resolved = try heir.data.image(7, flight: flight)
        precondition(resolved === image)
        flights.abort(flight)
    }

    static func walk(_ packet: any MTLBuffer, count: Int, data: LandscapeData) throws -> (records: [Record], triangles: Int) {
        let body = UnsafeBufferPointer(start: packet.contents().assumingMemoryBound(to: UInt32.self), count: count)
        var offset = body[3] & 2 != 0 ? 20 : 4
        var records = [Record]()
        var triangles = 0
        for _ in 0..<Int(body[0]) {
            let drawn = Int(body[offset + 4])
            offset += 24
            for _ in 0..<drawn {
                let draw = try data.draw(Int(body[offset]))
                if draw.primitive == .triangle { triangles += Int(body[offset + 2]) / 3 * Int(body[offset + 3]) }
                records.append(Record(offset: offset, draw: Int(body[offset]),
                                      textures: (offset + 6)..<(offset + 6 + draw.textures.count)))
                offset = ((offset + 6 + draw.textures.count + 3) & ~3) + draw.uniforms
            }
        }
        precondition(offset == count)
        return (records, triangles)
    }

    static func corrupted(_ packet: any MTLBuffer, count: Int, word: Int, value: UInt32,
                          device: any MTLDevice) -> any MTLBuffer {
        let copy = device.makeBuffer(bytes: packet.contents(), length: count * 4, options: .storageModeShared)!
        copy.contents().storeBytes(of: value, toByteOffset: word * 4, as: UInt32.self)
        return copy
    }

    static func encodeFailure(_ packet: any MTLBuffer, count: Int, data: LandscapeData, flights: MetalFlights,
                              slots: [LandscapeSlot], sampler: any MTLSamplerState,
                              input: LandscapeFrame) throws -> LandscapeFailure? {
        let flight = try flights.begin()!
        defer { flights.abort(flight) }
        var encoder = try LandscapeEncoder(flight: flight, slot: slots[flight.slot], packet: packet, count: count,
                                           data: data, mirrorSampler: sampler)
        do {
            _ = try encoder.encode(input, preserveDepth: false, timestamps: nil)
        } catch let failure as LandscapeFailure {
            return failure
        }
        return nil
    }

    static func checkEncoderOnScenes(_ device: any MTLDevice, _ library: any MTLLibrary, _ resources: URL) throws {
        let pipelines = try LandscapePipelines(device: device, library: library, samples: 4)
        let flights = try MetalFlights(device: device)
        let slots = try (0..<MetalFlights.capacity).map { _ in try LandscapeSlot(device: device, samples: pipelines.samples) }
        let sampling = MTLSamplerDescriptor()
        sampling.supportArgumentBuffers = true
        sampling.minFilter = .linear
        sampling.magFilter = .linear
        let mirrorSampler = device.makeSamplerState(descriptor: sampling)!
        let fixture = try JSONSerialization.jsonObject(with: Data(contentsOf: resources.appendingPathComponent("samples.json")))
        guard let samples = fixture as? [String: Any] else { throw LandscapeFailure.invalidFrame }
        let setup = #"{"config":{"mode":"duo","widthMm":110.93,"heightMm":157.72,"hinge":0.5,"angle":105},"size":{"width":450,"height":600,"top":70,"bottom":516}}"#
        var input = try LandscapeFrame(width: 900, height: 1200, ratio: 1, hinge: 0.5)
        var scenesWithTextures = 0
        for title in samples.keys.sorted() {
            let scene = try LandscapeScene(device: device, pipelines: pipelines, resources: resources)
            try scene.configure(setup)
            try scene.set(String(decoding: try JSONSerialization.data(withJSONObject: samples[title]!), as: UTF8.self))
            var last: (packet: any MTLBuffer, count: Int, records: [Record])?
            for frame in 1...12 {
                input.now = Double(frame) * 1000 / 120
                input.time = 12 + Double(frame) / 120
                input.delta = 1000.0 / 120
                guard let flight = try flights.begin() else { preconditionFailure() }
                let slot = slots[flight.slot]
                let commands = try scene.frame(input, jitter: .zero, slot: flight.slot, target: slot, frameID: frame)
                let (packet, count) = try scene.takeDirectPacket(from: commands)
                    ?? commands.withLandscapeBytes { (try slot.upload($0), $0.count / 4) }
                try scene.data.prepare(flight)
                var encoder = try LandscapeEncoder(flight: flight, slot: slot, packet: packet, count: count,
                                                   data: scene.data, mirrorSampler: mirrorSampler)
                let preserve = frame % 2 == 0
                let surface = try encoder.encode(input, preserveDepth: preserve, timestamps: nil)
                let depth = try surface.depth(preserving: preserve)
                precondition(depth.storageMode == (preserve ? .private : .memoryless))
                precondition(flight.residency.containsAllocation(depth) == preserve)
                precondition(surface.storedDepth.map { flight.residency.containsAllocation($0) == preserve } ?? !preserve)
                let expected = try walk(packet, count: count, data: scene.data)
                precondition(encoder.draws == expected.records.count && encoder.triangles == expected.triangles)
                let resident = flight.residency.allocationCount
                let stable = try scene.data.stableAllocations()
                let body = UnsafeBufferPointer(start: packet.contents().assumingMemoryBound(to: UInt32.self), count: count)
                for record in expected.records {
                    let draw = try scene.data.draw(record.draw)
                    for buffer in draw.attributes.map({ $0.buffer }) + (draw.index > 0 ? [draw.index] : []) {
                        let version = try scene.data.buffer(buffer, flight: flight)
                        precondition(stable.containsAllocation(version.buffer) || flight.residency.containsAllocation(version.buffer))
                    }
                    for word in record.textures where body[word] != 0 {
                        let image = try scene.data.image(Int(body[word]), flight: flight)
                        precondition(stable.containsAllocation(image.texture) || flight.residency.containsAllocation(image.texture))
                    }
                }
                precondition(flight.residency.allocationCount == resident)
                last = (packet: packet, count: count, records: expected.records)
                flights.abort(flight)
            }
            guard let last, let first = last.records.first else { preconditionFailure() }
            let unknownDraw = corrupted(last.packet, count: last.count, word: first.offset, value: 0x7fff_ffff, device: device)
            guard case .vertexLayout? = try encodeFailure(unknownDraw, count: last.count, data: scene.data, flights: flights,
                                                           slots: slots, sampler: mirrorSampler, input: input) else {
                preconditionFailure()
            }
            let words = UnsafeBufferPointer(start: last.packet.contents().assumingMemoryBound(to: UInt32.self), count: last.count)
            if let word = last.records.lazy.flatMap({ $0.textures }).first(where: { words[$0] != 0 }) {
                let unknownImage = corrupted(last.packet, count: last.count, word: word, value: 0x7fff_fff0, device: device)
                guard case .missingImage? = try encodeFailure(unknownImage, count: last.count, data: scene.data, flights: flights,
                                                               slots: slots, sampler: mirrorSampler, input: input) else {
                    preconditionFailure()
                }
                scenesWithTextures += 1
            }
            let flight = try flights.begin()!
            do {
                _ = try LandscapeEncoder(flight: flight, slot: slots[flight.slot], packet: last.packet, count: last.count - 1,
                                         data: scene.data, mirrorSampler: mirrorSampler)
                preconditionFailure()
            } catch LandscapeFailure.command {}
            flights.abort(flight)
        }
        precondition(scenesWithTextures > 0)
    }

    static func main() throws {
        let resources = URL(filePath: CommandLine.arguments[1], directoryHint: .isDirectory)
        let device = MTLCreateSystemDefaultDevice()!
        let library = try device.makeLibrary(URL: resources.appendingPathComponent("default.metallib"))
        try checkStreamsAgainstModel(device, library, resources)
        try checkResidencyFollowsWrites(device, library, resources)
        try checkStreamCopiesOnlyChangedBytes(device, library, resources)
        try checkSyncCopiesOnlyPendingBytes(device, library, resources)
        try checkStableResidencyFollowsTables(device, library, resources)
        try checkBoundPixelView(device, library, resources)
        try checkRowImagesJoinEveryFlight(device, library, resources)
        try checkSerialsSpanRings(device, library, resources)
        try checkTableShadow(device)
        try checkBoundsAtOwners(device, library, resources)
        try checkDrawInputsFollowStreams(device, library, resources)
        try checkSurfacePassesAndSlots(device)
        try checkDeferredResolveUpdatesStableResidency(device, library, resources)
        try checkEncoderOnScenes(device, library, resources)
        print("Binding checks passed")
    }
}
