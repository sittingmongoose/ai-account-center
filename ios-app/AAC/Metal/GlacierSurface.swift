import Foundation
import JavaScriptCore

enum GlacierSurface {
    static func install(in context: JSContext) {
        let build: @convention(block) (JSValue) -> JSValue? = { input in
            guard let context = input.context, let values = copyInput(input),
                  let lane = Lane(values) else { return nil }
            return lane.mesh(in: context)
        }
        context.setObject(build, forKeyedSubscript: "__aacGlacier" as NSString)
    }

    private static func copyInput(_ input: JSValue) -> [Double]? {
        guard let js = unsafe input.context?.jsGlobalContextRef, let value = unsafe input.jsValueRef,
              unsafe JSValueGetTypedArrayType(js, value, nil) == kJSTypedArrayTypeFloat64Array,
              let object = unsafe JSValueToObject(js, value, nil) else { return nil }
        let count = unsafe JSObjectGetTypedArrayLength(js, object, nil)
        let offset = unsafe JSObjectGetTypedArrayByteOffset(js, object, nil)
        guard count >= 11, count <= 1 << 20, offset >= 0,
              let buffer = unsafe JSObjectGetTypedArrayBuffer(js, object, nil),
              unsafe JSObjectGetArrayBufferByteLength(js, buffer, nil) - offset >= count * MemoryLayout<Double>.stride
        else { return nil }
        var result = [Double](repeating: 0, count: count)
        guard let address = unsafe JSObjectGetArrayBufferBytesPtr(js, buffer, nil) else { return nil }
        withExtendedLifetime(input) {
            result.withUnsafeMutableBytes { bytes in
                unsafe bytes.copyMemory(from: UnsafeRawBufferPointer(start: address.advanced(by: offset), count: bytes.count))
            }
        }
        return result
    }

    private static func output<T: BitwiseCopyable>(_ values: [T], _ type: JSTypedArrayType, in context: JSContext) -> JSValue? {
        guard let js = unsafe context.jsGlobalContextRef,
              let object = unsafe JSObjectMakeTypedArray(js, type, values.count, nil),
              let array = unsafe JSValue(jsValueRef: object, in: context),
              unsafe JSObjectGetTypedArrayByteLength(js, object, nil) == values.count * MemoryLayout<T>.stride
        else { return nil }
        if values.isEmpty { return array }
        guard let address = unsafe JSObjectGetTypedArrayBytesPtr(js, object, nil) else { return nil }
        values.withUnsafeBytes { unsafe address.copyMemory(from: $0.baseAddress!, byteCount: $0.count) }
        return array
    }

    private struct Column {
        let x, height, state, front, rear, shoulder: Double
    }

    private struct Lane {
        let steps, rear: Int
        let z, back, width: Double
        let columns: [Column]
        let strips: [(Int, Int)]

        init?(_ values: [Double]) {
            guard let steps = Int(exactly: values[0]), (2...62).contains(steps),
                  let rear = Int(exactly: values[1]), (1..<steps).contains(rear),
                  let count = Int(exactly: values[5]), count > 0, count <= 262144 / (steps + 1),
                  values.count >= 6 + count * 3 + 2 else { return nil }
            let start = 6 + count * 3
            guard (values.count - start).isMultiple(of: 2), values.count - start <= 524288 / steps,
                  values[2...4].allSatisfy({ abs($0) <= 1024 }) else { return nil }
            self.steps = steps
            self.rear = rear
            z = values[2]
            back = values[3]
            width = values[4]
            var columns = [Column]()
            columns.reserveCapacity(count)
            for i in stride(from: 6, to: start, by: 3) {
                let x = values[i], height = values[i + 1], state = values[i + 2]
                guard abs(x) <= 1024, height.isFinite, state == -1 || state == 0 || state == 1 else { return nil }
                let front = 0.56 + 0.24 * noise(x * 0.16, 1) + 0.14 * noise(x * 0.54, 2) + 0.06 * noise(x * 1.46, 6)
                let behind = 0.53 + 0.31 * noise(x * 0.26, 3) + 0.16 * noise(x, 4)
                columns.append(Column(x: x, height: height, state: state,
                                      front: front * (back + width - z), rear: behind * (back - z),
                                      shoulder: 0.28 + 0.55 * noise(x * 0.32, z * 0.47)))
            }
            self.columns = columns
            var strips = [(Int, Int)]()
            strips.reserveCapacity((values.count - start) / 2)
            for i in stride(from: start, to: values.count, by: 2) {
                guard let a = Int(exactly: values[i]), columns.indices.contains(a),
                      let b = Int(exactly: values[i + 1]), columns.indices.contains(b) else { return nil }
                strips.append((a, b))
            }
            self.strips = strips
        }

        func mesh(in context: JSContext) -> JSValue? {
            let stride = steps + 1
            let count = columns.count * stride
            var rest = [Float](repeating: 0, count: count * 3)
            var geology = [Float](repeating: 0, count: count * 3)
            var profile = [Float](repeating: 0, count: columns.count)
            var rise = [Double](repeating: 0, count: columns.count)
            var altitudes = [Double](repeating: 0, count: count)
            var surface = [Double](repeating: 0, count: count)
            for j in 0...steps {
                let d = j < rear ? Double(rear - j) / Double(rear) : Double(j - rear) / Double(steps - rear)
                let crest = 1 - smoothstep(d, 0, 0.18)
                let interior = d > 0 && d < 1
                if interior { shapeRow(&profile, &rise, d, lerp(z, j < rear ? back : back + width, d)) }
                for i in columns.indices {
                    let column = columns[i]
                    let reach = column.state < 0 ? d : d * (1 + column.shoulder * (1 - d))
                    let depth = z + reach * (j < rear ? column.rear : column.front)
                    let v = i * stride + j
                    let k = 3 * v
                    let altitude = interior ? lerp(Double(profile[i]), column.height, crest) : column.height
                    altitudes[v] = altitude
                    surface[v] = column.state < 0 ? 1 - smoothstep(d, 0, 0.52) : relief(column.x, depth, d, altitude)
                    rest[k] = Float(column.x)
                    rest[k + 2] = Float(depth)
                    geology[k] = Float(d)
                    geology[k + 1] = Float(column.state)
                }
            }
            let sculpted = bandLimit(surface, stride)
            for v in 0..<count { rest[3 * v + 1] = Float(altitudes[v] * sculpted[v]) }
            shadeIce(rest, &geology, stride)
            let (indices, owners) = triangles(rest, stride)
            let needsWide = indices.contains { $0 >= 65535 }
            guard let position = output(rest, kJSTypedArrayTypeFloat32Array, in: context),
                  let ice = output(geology, kJSTypedArrayTypeFloat32Array, in: context),
                  let index = needsWide ? output(indices, kJSTypedArrayTypeUint32Array, in: context)
                                        : output(indices.map { UInt16($0) }, kJSTypedArrayTypeUint16Array, in: context),
                  let normal = output(normals(rest, indices), kJSTypedArrayTypeFloat32Array, in: context),
                  let faces = output(owners, kJSTypedArrayTypeUint32Array, in: context) else { return nil }
            return JSValue(object: [position, ice, index, normal, faces], in: context)
        }

        func bandLimit(_ surface: [Double], _ stride: Int) -> [Double] {
            var across = surface, sculpted = surface
            func interior(_ j: Int) -> Bool { j > 0 && j < stride - 1 && j != rear }
            func joins(_ i: Int, _ step: Int) -> Int {
                var n = i + step
                while columns.indices.contains(n) && columns[n].x == columns[i].x { n += step }
                return columns.indices.contains(n) && columns[n].state >= 0 ? n : i
            }
            for i in columns.indices where columns[i].state >= 0 {
                let left = joins(i, -1) * stride, right = joins(i, 1) * stride, row = i * stride
                for j in 1..<(stride - 1) where interior(j) {
                    across[row + j] = 0.25 * (surface[left + j] + 2 * surface[row + j] + surface[right + j])
                }
            }
            for i in columns.indices where columns[i].state >= 0 {
                let row = i * stride
                for j in 1..<(stride - 1) where interior(j) {
                    sculpted[row + j] = 0.25 * (across[row + j - 1] + 2 * across[row + j] + across[row + j + 1])
                }
            }
            return sculpted
        }

        func shapeRow(_ profile: inout [Float], _ rise: inout [Double], _ d: Double, _ z: Double) {
            let slope = 6.7 / pow(d + 0.065, 1.08)
            for i in columns.indices {
                let column = columns[i]
                let dx = i == 0 ? 0 : max(0, column.x - columns[i - 1].x)
                rise[i] = dx == 0 ? 0 : dx * slope * (0.58 + 0.87 * noise(column.x * 0.41, z * 0.25))
                profile[i] = Float(i > 0 && column.state >= 0
                    ? min(column.height, Double(profile[i - 1]) + rise[i]) : column.height)
            }
            for i in columns.indices.dropLast().reversed() where columns[i].state >= 0 {
                profile[i] = Float(min(Double(profile[i]), Double(profile[i + 1]) + rise[i + 1]))
            }
        }

        func shadeIce(_ rest: [Float], _ geology: inout [Float], _ stride: Int) {
            var horizon = [Float](repeating: 0, count: columns.count * stride)
            for i in columns.indices {
                let start = i * stride
                let dx = i == 0 ? 0 : columns[i].x - columns[i - 1].x
                let last = start - 1
                var left = start - stride
                for k in start..<(start + stride) {
                    let y = rest[k * 3 + 1]
                    horizon[k] = y
                    if i == 0 || columns[i].height == 0 || columns[i].state < 0 { continue }
                    let depth = Double(rest[k * 3 + 2]) + 0.424 * dx
                    while left < last && Double(rest[3 * (left + 1) + 2]) < depth { left += 1 }
                    if left == last || depth < Double(rest[3 * left + 2]) { continue }
                    let near = Double(rest[3 * left + 2])
                    let t = (depth - near) / (Double(rest[3 * (left + 1) + 2]) - near)
                    let blocker = lerp(Double(horizon[left]), Double(horizon[left + 1]), t) - dx * 0.45
                    horizon[k] = Float(max(Double(y), blocker))
                    geology[k * 3 + 2] = Float(smoothstep(blocker - Double(y), 0, 2.3))
                }
            }
        }

        func triangles(_ rest: [Float], _ stride: Int) -> ([UInt32], [UInt32]) {
            var indices = [UInt32](), owners = [UInt32]()
            indices.reserveCapacity(strips.count * steps * 6)
            owners.reserveCapacity(strips.count * steps * 2)
            func vertex(_ i: Int, _ j: Int) -> UInt32 {
                let k = i * stride + j
                if i > 0 && columns[i].x == columns[i - 1].x && columns[i].state == columns[i - 1].state
                    && rest[k * 3 + 1] == rest[(k - stride) * 3 + 1] { return UInt32(k - stride) }
                return UInt32(k)
            }
            for (owner, strip) in strips.enumerated() {
                let (a, b) = strip
                var left = vertex(a, 0), right = vertex(b, 0)
                for j in 1...steps {
                    let nextLeft = vertex(a, j), nextRight = vertex(b, j)
                    if left != right {
                        indices.append(left)
                        indices.append(nextLeft)
                        indices.append(right)
                        owners.append(UInt32(owner))
                    }
                    if nextLeft != nextRight {
                        indices.append(right)
                        indices.append(nextLeft)
                        indices.append(nextRight)
                        owners.append(UInt32(owner))
                    }
                    left = nextLeft
                    right = nextRight
                }
            }
            return (indices, owners)
        }
    }

    static func normals(_ rest: [Float], _ indices: [UInt32]) -> [Float] {
        var result = [Float](repeating: 0, count: rest.count)
        accumulate(rest, indices, into: &result)
        return result
    }

    static func updateNormals(_ points: UnsafeMutableBufferPointer<Float>, _ faces: [UInt32], into normals: inout [Float]) {
        unsafe accumulate(points, faces, into: &normals)
    }

    static func normals(_ rest: [Float], _ indices: [UInt32], into output: UnsafeMutableBufferPointer<Float>) {
        precondition(output.count == rest.count)
        var result = unsafe output
        unsafe accumulate(rest, indices, into: &result)
    }

    private static func accumulate<Points: RandomAccessCollection, Output: MutableCollection & RandomAccessCollection>(
        _ rest: Points, _ indices: [UInt32], into result: inout Output
    ) where Points.Index == Int, Points.Element == Float, Output.Index == Int, Output.Element == Float {
        for i in result.indices { result[i] = 0 }
        for i in stride(from: 0, to: indices.count, by: 3) {
            let a = Int(indices[i]) * 3, b = Int(indices[i + 1]) * 3, c = Int(indices[i + 2]) * 3
            let ux = Double(rest[c]) - Double(rest[b])
            let uy = Double(rest[c + 1]) - Double(rest[b + 1])
            let uz = Double(rest[c + 2]) - Double(rest[b + 2])
            let vx = Double(rest[a]) - Double(rest[b])
            let vy = Double(rest[a + 1]) - Double(rest[b + 1])
            let vz = Double(rest[a + 2]) - Double(rest[b + 2])
            let x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx
            func add(_ vertex: Int) {
                result[vertex] = Float(Double(result[vertex]) + x)
                result[vertex + 1] = Float(Double(result[vertex + 1]) + y)
                result[vertex + 2] = Float(Double(result[vertex + 2]) + z)
            }
            add(a)
            add(b)
            add(c)
        }
        for i in stride(from: 0, to: result.count, by: 3) {
            let x = Double(result[i]), y = Double(result[i + 1]), z = Double(result[i + 2])
            let length = (x * x + y * y + z * z).squareRoot()
            let scale = length == 0 ? 1 : 1 / length
            result[i] = Float(x * scale)
            result[i + 1] = Float(y * scale)
            result[i + 2] = Float(z * scale)
        }
    }

    private static func hash(_ i: Int, _ j: Int) -> Double {
        var h = (UInt32(truncatingIfNeeded: i) &* 374761393) &+ (UInt32(truncatingIfNeeded: j) &* 668265263)
        h = (h ^ (h >> 13)) &* 1274126177
        return Double(h ^ (h >> 16)) / 4294967296
    }

    private static let lattice = (0..<8192).map { hash($0 % 128 - 64, $0 / 128 - 32) }

    private static func lerp(_ a: Double, _ b: Double, _ t: Double) -> Double {
        (1 - t) * a + t * b
    }

    private static func smoothstep(_ x: Double, _ low: Double, _ high: Double) -> Double {
        if x <= low { return 0 }
        if x >= high { return 1 }
        let t = (x - low) / (high - low)
        return t * t * (3 - 2 * t)
    }

    private static func noise(_ x: Double, _ z: Double) -> Double {
        let i = Int(floor(x)), j = Int(floor(z))
        let u = x - Double(i), v = z - Double(j)
        let a = u * u * (3 - 2 * u), b = v * v * (3 - 2 * v)
        if i < -64 || i >= 63 || j < -32 || j >= 31 {
            return lerp(lerp(hash(i, j), hash(i + 1, j), a), lerp(hash(i, j + 1), hash(i + 1, j + 1), a), b)
        }
        let k = (j + 32) * 128 + i + 64
        return lerp(lerp(lattice[k], lattice[k + 1], a), lerp(lattice[k + 128], lattice[k + 129], a), b)
    }

    private static func relief(_ x: Double, _ z: Double, _ d: Double, _ altitude: Double) -> Double {
        if d == 0 || d == 1 { return 1 - d }
        let basin = noise(0.19 * x, 0.18 * z)
        let flow = x + 0.16 * z + 1.27 * (basin - 0.5)
        let slab = noise(0.56 * flow, 0.32 * z)
        let rib = abs(noise(1.19 * flow + 0.62 * slab, 0.49 * z) - 0.5) * 2
        let rimCut = 1 - smoothstep(rib, 0, 0.37)
        let arch = 4 * d * (1 - d)
        let tongue = d + arch * (0.31 * (basin - 0.5) + 0.135 * (slab - 0.5) + 0.041 * rimCut)
        let ledge = noise(0.29 * x + 0.23 * z, 4.7)
        let first = 0.11 + 0.28 * ledge
        let second = 0.57 + 0.19 * noise(0.43 * x - 0.14 * z, 9.2)
        let upper = smoothstep(tongue, first, first + 0.058 + 0.11 * slab)
        let fall = smoothstep(tongue, second, second + 0.073 + 0.12 * basin)
        let scarp = 0.55 * tongue + 0.28 * upper + 0.17 * fall
        let shelf = abs(noise(0.34 * flow + 0.024 * z, 1.41 * z + 0.43 * slab) - 0.46)
        let chasm = (1 - smoothstep(shelf, 0, 0.14)) * smoothstep(slab, 0.29, 0.72)
        let cut = 0.077 * chasm + 0.157 * rimCut * smoothstep(basin, 0.2, 0.67)
        let rift = abs(noise(0.86 * flow + 0.32 * z + 0.61 * slab, 0.67 * z + 0.62 * basin) - 0.5)
        let broken = (1 - smoothstep(altitude, 0.8, 5.2)) * arch
        let floor = 0.46 + 0.47 * slab + 0.24 * rib - 0.42 * (1 - smoothstep(rift, 0, 0.18))
        let low = max(0.08, floor + (0.116 - 0.15 * chasm) * sin(3.9 * z + flow))
        let bank = smoothstep(d, 0.58, 0.79) * (1 - smoothstep(d, 0.79, 1))
        let talus = (0.24 * basin + 0.09 * slab + 0.13 * rib) * bank
        let high = (1 - scarp - arch * cut) * (1 - smoothstep(d, 0.7, 1)) + 0.31 * talus
        let base = low * (1 - smoothstep(d, 0.59, 1))
        return max(0, min(1, lerp(high, base, broken)))
    }
}
