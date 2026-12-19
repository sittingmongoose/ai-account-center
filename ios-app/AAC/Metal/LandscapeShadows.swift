import Foundation
import JavaScriptCore

enum LandscapeShadows {
    private static let iceWidth = 416, iceHeight = 232
    private static let rockWidth = 56 * 12, rockHeight = 74 * 12
    private static let rise = 0.46 / (0.86 * 0.86 + 0.55 * 0.55)

    static func install(in context: JSContext) {
        let imprint: @convention(block) (JSValue, JSValue, JSValue, JSValue) -> Bool = { points, index, geology, heights in
            guard let mesh = Mesh(points, index),
                  let field: [Float] = copy(geology, kJSTypedArrayTypeFloat32Array, mesh.points.count),
                  let projected = mesh.project(ice: true, x: 0, z: 0) else { return false }
            return unsafe withBuffer(heights, kJSTypedArrayTypeFloat32Array, iceWidth * iceHeight) { (values: UnsafeMutableBufferPointer<Float>) in
                mesh.rasterize(projected, field: field) { k, a, b, c, s, t in
                    let h = a * (1 - s - t) + b * s + c * t
                    if h > Double(unsafe values[k]) { unsafe values[k] = Float(h) }
                }
                return true
            } ?? false
        }
        let light: @convention(block) (JSValue, JSValue) -> Bool = { heights, pixels in
            let count = iceWidth * iceHeight
            guard let values: [Float] = copy(heights, kJSTypedArrayTypeFloat32Array, count),
                  values.allSatisfy({ $0 >= 0 && $0 <= 1024 }) else { return false }
            return unsafe withBuffer(pixels, kJSTypedArrayTypeUint8Array, count * 4) { (bytes: UnsafeMutableBufferPointer<UInt8>) in
                for row in 0..<iceHeight {
                    var horizon = 0.0, caster = 0
                    for x in 0..<iceWidth {
                        let k = row * iceWidth + x
                        let height = Double(values[k])
                        horizon -= 0.45 / 4
                        if height >= horizon {
                            horizon = height
                            caster = x
                        }
                        unsafe bytes[4 * k] = UInt8(min(255, height * 160))
                        unsafe bytes[4 * k + 1] = UInt8(truncatingIfNeeded: Int(horizon * 255 / 32))
                        unsafe bytes[4 * k + 2] = UInt8(min(255, caster * 255 / 300))
                        unsafe bytes[4 * k + 3] = UInt8(min(255, (x - caster) * 2))
                    }
                }
                return true
            } ?? false
        }
        let cast: @convention(block) (JSValue, JSValue, Double, Double, JSValue) -> Bool = { points, index, x, z, pixels in
            guard abs(x) <= 1024, abs(z) <= 1024, let mesh = Mesh(points, index),
                  let projected = mesh.project(ice: false, x: x, z: z) else { return false }
            return unsafe withBuffer(pixels, kJSTypedArrayTypeUint8Array, rockWidth * rockHeight * 2) { (bytes: UnsafeMutableBufferPointer<UInt8>) in
                mesh.rasterize(projected, field: nil) { k, a, b, c, u, v in
                    let depth = Int((a + u * (b - a) + v * (c - a)).rounded())
                    let i = 2 * k
                    guard depth > (unsafe Int(bytes[i]) * 256 + Int(bytes[i + 1])) else { return }
                    unsafe bytes[i] = UInt8(truncatingIfNeeded: depth >> 8)
                    unsafe bytes[i + 1] = UInt8(truncatingIfNeeded: depth)
                }
                return true
            } ?? false
        }
        context.setObject(imprint, forKeyedSubscript: "__aacImprint" as NSString)
        context.setObject(light, forKeyedSubscript: "__aacIceLight" as NSString)
        context.setObject(cast, forKeyedSubscript: "__aacCast" as NSString)
    }

    static func installNormals(in context: JSContext, compute: @escaping ([Float], [UInt32]) -> [Float]) {
        let surface: @convention(block) (JSValue, JSValue, JSValue) -> Bool = { points, index, output in
            guard let mesh = Mesh(points, index) else { return false }
            let normals = compute(mesh.points, mesh.faces)
            return unsafe withBuffer(output, kJSTypedArrayTypeFloat32Array, normals.count) { (values: UnsafeMutableBufferPointer<Float>) in
                for i in normals.indices { unsafe values[i] = normals[i] }
                return true
            } ?? false
        }
        context.setObject(surface, forKeyedSubscript: "__aacNormals" as NSString)
    }

    private static func withBuffer<Element: BitwiseCopyable, Result>(
        _ input: JSValue, _ type: JSTypedArrayType, _ required: Int?,
        _ body: (UnsafeMutableBufferPointer<Element>) -> Result
    ) -> Result? {
        guard let js = unsafe input.context?.jsGlobalContextRef, let value = unsafe input.jsValueRef,
              unsafe JSValueGetTypedArrayType(js, value, nil) == type,
              let object = unsafe JSValueToObject(js, value, nil) else { return nil }
        let count = unsafe JSObjectGetTypedArrayLength(js, object, nil)
        let offset = unsafe JSObjectGetTypedArrayByteOffset(js, object, nil)
        let stride = MemoryLayout<Element>.stride
        guard count > 0, count <= 1 << 21, required == nil || required == count,
              offset >= 0, offset.isMultiple(of: stride),
              unsafe JSObjectGetTypedArrayByteLength(js, object, nil) == count * stride,
              let buffer = unsafe JSObjectGetTypedArrayBuffer(js, object, nil),
              unsafe JSObjectGetArrayBufferByteLength(js, buffer, nil) - offset >= count * stride,
              let address = unsafe JSObjectGetArrayBufferBytesPtr(js, buffer, nil) else { return nil }
        return withExtendedLifetime(input) {
            let start = unsafe address.advanced(by: offset).assumingMemoryBound(to: Element.self)
            return unsafe body(UnsafeMutableBufferPointer(start: start, count: count))
        }
    }

    private static func copy<T: BitwiseCopyable>(_ input: JSValue, _ type: JSTypedArrayType, _ count: Int? = nil) -> [T]? {
        unsafe withBuffer(input, type, count) { (buffer: UnsafeMutableBufferPointer<T>) in unsafe Array(buffer) }
    }

    private struct Vertex {
        let x, y, depth: Double

        init(_ x: Double, _ y: Double, _ depth: Double) {
            self.x = Double(Float(x))
            self.y = Double(Float(y))
            self.depth = Double(Float(depth))
        }
    }

    private struct Mesh {
        let points: [Float]
        let faces: [UInt32]

        init?(_ position: JSValue, _ index: JSValue) {
            guard let data: [Float] = copy(position, kJSTypedArrayTypeFloat32Array),
                  data.count.isMultiple(of: 3), data.allSatisfy({ abs($0) <= 1024 }) else { return nil }
            points = data
            if let narrow: [UInt16] = copy(index, kJSTypedArrayTypeUint16Array) {
                faces = narrow.map(UInt32.init)
            } else if let wide: [UInt32] = copy(index, kJSTypedArrayTypeUint32Array) {
                faces = wide
            } else { return nil }
            let count = data.count / 3
            guard faces.count.isMultiple(of: 3), faces.allSatisfy({ $0 < count }) else { return nil }
        }

        func project(ice: Bool, x: Double, z: Double) -> [Vertex]? {
            var projected = [Vertex]()
            projected.reserveCapacity(points.count / 3)
            for i in stride(from: 0, to: points.count, by: 3) {
                let px = Double(points[i]) + x, py = Double(points[i + 1]), pz = Double(points[i + 2]) + z
                if ice {
                    let vertex = Vertex((px + 38) * 4 - 0.5, (pz + 0.424 * px + 34) * 4 - 0.5, py)
                    guard vertex.x > -1, vertex.x < Double(iceWidth),
                          vertex.y > -1, vertex.y < Double(iceHeight) else { return nil }
                    projected.append(vertex)
                } else {
                    let depth = -0.86 * px - 0.55 * pz
                    projected.append(Vertex((-0.55 * px + 0.86 * pz + 28) * 12 - 0.5,
                                            (py - rise * depth + 20) * 12 - 0.5, (depth + 64) * 512))
                }
            }
            return projected
        }

        func rasterize(_ vertices: [Vertex], field: [Float]?,
                       write: (Int, Double, Double, Double, Double, Double) -> Void) {
            let width = field == nil ? rockWidth : iceWidth
            let height = field == nil ? rockHeight : iceHeight
            for i in stride(from: 0, to: faces.count, by: 3) {
                let first = Int(faces[i])
                if let field, field[3 * first + 1] < 0 { continue }
                let a = vertices[first], b = vertices[Int(faces[i + 1])], c = vertices[Int(faces[i + 2])]
                let bx = b.x - a.x, by = b.y - a.y, cx = c.x - a.x, cy = c.y - a.y
                let area = bx * cy - by * cx
                if field == nil ? area < 0.0001 : area >= 0 { continue }
                let x0 = field == nil ? a.x + min(0, bx, cx) : min(a.x, b.x, c.x)
                let x1 = field == nil ? a.x + max(0, bx, cx) : max(a.x, b.x, c.x)
                let left = max(0, Int(ceil(x0)))
                let right = min(width - 1, Int(floor(x1)))
                if left > right { continue }
                let y0 = field == nil ? a.y + min(0, by, cy) : min(a.y, b.y, c.y)
                let y1 = field == nil ? a.y + max(0, by, cy) : max(a.y, b.y, c.y)
                let back = max(0, Int(ceil(y0)))
                let front = min(height - 1, Int(floor(y1)))
                if back > front { continue }
                for row in back...front {
                    let dy = Double(row) - a.y
                    for column in left...right {
                        let dx = Double(column) - a.x
                        let u = (dx * cy - dy * cx) / area
                        let v = (dy * bx - dx * by) / area
                        if u < 0 || v < 0 || u + v > 1 { continue }
                        write(row * width + column, a.depth, b.depth, c.depth, u, v)
                    }
                }
            }
        }
    }
}
