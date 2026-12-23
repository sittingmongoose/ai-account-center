import Accelerate
import CoreGraphics
import CoreText
import Foundation
import JavaScriptCore
import Synchronization

nonisolated enum MetalTypography {
    private static let keyLimit = 16_384
    private static let batchLimit = 12

    @discardableResult
    static func install(in context: JSContext) -> WarmCaptions {
        let fonts = CaptionFonts()
        let cache = WarmCaptions()
        let warm: @convention(block) (JSValue) -> Void = { value in
            guard value.isString, value.forProperty("length").toDouble() <= Double(batchLimit * (2 * keyLimit + 3) + 1),
                  let json = value.toString(),
                  let batch = try? JSONDecoder().decode(Batch.self, from: Data(json.utf8))
            else { return }
            cache.replace(with: batch.keys)
        }
        let prepared: @convention(block) (JSValue) -> JSValue? = { value in
            guard value.isString, value.forProperty("length").toDouble() <= Double(keyLimit),
                  let json = value.toString(), let context = value.context,
                  let pixels = cache.take(Data(json.utf8)) else { return nil }
            return copy(pixels, into: context)
        }
        let raster: @convention(block) (JSValue) -> JSValue? = { value in
            guard value.isString, value.forProperty("length").toDouble() <= Double(keyLimit),
                  let json = value.toString(), let context = value.context
            else { return nil }
            let key = Data(json.utf8)
            if let pixels = cache.take(key) {
                return copy(pixels, into: context)
            }
            guard let caption = Caption.decode(key) else { return nil }
            return array(in: context, count: caption.byteCount) { caption.draw(into: $0, fonts: fonts) }
        }
        context.setObject(prepared, forKeyedSubscript: "__aacPreparedCaption" as NSString)
        context.setObject(warm, forKeyedSubscript: "__aacWarmCaptions" as NSString)
        context.setObject(raster, forKeyedSubscript: "__aacCaption" as NSString)
        return cache
    }

    private static func copy(_ pixels: Data, into context: JSContext) -> JSValue? {
        array(in: context, count: pixels.count) { bytes in
            pixels.copyBytes(to: bytes.assumingMemoryBound(to: UInt8.self), count: pixels.count)
            return true
        }
    }

    private static func array(in context: JSContext, count: Int, fill: (UnsafeMutableRawPointer) -> Bool) -> JSValue? {
        guard let array = JSObjectMakeTypedArray(context.jsGlobalContextRef, kJSTypedArrayTypeUint8Array, count, nil),
              let result = JSValue(jsValueRef: array, in: context),
              let bytes = JSObjectGetTypedArrayBytesPtr(context.jsGlobalContextRef, array, nil), fill(bytes)
        else { return nil }
        return result
    }

    private struct Batch: Decodable {
        var keys: [Data] = []

        init(from decoder: Decoder) throws {
            var items = try decoder.unkeyedContainer()
            while !items.isAtEnd && items.currentIndex < batchLimit {
                let json = try items.decode(String.self)
                guard json.utf16.count <= keyLimit else { continue }
                let key = Data(json.utf8)
                if !keys.contains(key) { keys.append(key) }
            }
        }
    }

    struct Demand: Sendable {
        private var pending: [Data] = []
        private var ready: [Data: Data] = [:]
        private var running = false

        var bytes: Int { ready.values.reduce(0) { $0 + $1.count } }
        private var remaining: Int { 16 * 1024 * 1024 - bytes }

        mutating func replace(with keys: [Data]) -> Bool {
            ready = ready.filter { keys.contains($0.key) }
            pending = keys.filter { ready[$0] == nil }
            guard !running, !pending.isEmpty else { return false }
            running = true
            return true
        }

        mutating func next() -> (key: Data, limit: Int)? {
            guard let key = pending.first else {
                running = false
                return nil
            }
            return (key, remaining)
        }

        mutating func finish(_ work: (key: Data, limit: Int), pixels: Data?) {
            guard let index = pending.firstIndex(of: work.key) else { return }
            if pixels == nil && remaining > work.limit { return }
            pending.remove(at: index)
            if let pixels, pixels.count <= remaining { ready[work.key] = pixels }
        }

        mutating func take(_ key: Data) -> Data? {
            ready.removeValue(forKey: key)
        }
    }

    final class WarmCaptions: Sendable {
        let worker = DispatchQueue(label: "aac.captions", qos: .utility)
        private let state = Mutex(Demand())

        var preparedBytes: Int { state.withLock { $0.bytes } }

        fileprivate func take(_ key: Data) -> Data? {
            state.withLockIfAvailable { $0.take(key) } ?? nil
        }

        fileprivate func replace(with keys: [Data]) {
            guard state.withLock({ $0.replace(with: keys) }) else { return }
            worker.async(flags: .enforceQoS) { [weak self] in
                let fonts = CaptionFonts()
                while let work = self?.state.withLock({ $0.next() }) {
                    let pixels = autoreleasepool {
                        Caption.decode(work.key)?.prepare(limit: work.limit, fonts: fonts)
                    }
                    self?.state.withLock { $0.finish(work, pixels: pixels) }
                }
            }
        }
    }

    private final class CaptionFonts {
        private struct Style: Equatable {
            let points, weight: CGFloat
            let mono: Bool
        }

        private var primary: (style: Style, font: CTFont)?

        func primaryFont(for caption: Caption) -> CTFont {
            let points = caption.lineHeight * min(1, max(0.01, caption.size))
            let style = Style(points: points, weight: caption.weight, mono: caption.mono)
            if let primary, primary.style == style { return primary.font }
            let font = caption.face(at: points)
            primary = (style, font)
            return font
        }
    }

    private struct Caption: Decodable, Sendable {
        let width, height: Int
        let lines: [String]
        let secondary: String?
        let color, secondaryColor: UInt32
        let background: UInt32?
        let size, weight: CGFloat
        let align: String
        let mono, shadow, readout, fit: Bool

        var rows: Int { lines.count + (secondary == nil ? 0 : 1) }
        var lineHeight: CGFloat { CGFloat(height) / CGFloat(rows) }

        var byteCount: Int { width * height * 4 }

        static func decode(_ key: Data) -> Caption? {
            guard let caption = try? JSONDecoder().decode(Caption.self, from: key),
                  (1...12).contains(caption.lines.count), (64...2048).contains(caption.width),
                  (caption.rows...2048).contains(caption.height), caption.size.isFinite, caption.weight.isFinite
            else { return nil }
            return caption
        }

        func prepare(limit: Int, fonts: CaptionFonts) -> Data? {
            guard byteCount <= limit else { return nil }
            var pixels = Data(count: byteCount)
            let drawn = pixels.withUnsafeMutableBytes { draw(into: $0.baseAddress!, fonts: fonts) }
            return drawn ? pixels : nil
        }

        func draw(into bytes: UnsafeMutableRawPointer, fonts: CaptionFonts) -> Bool {
            guard paint(into: bytes, fonts: fonts) else { return false }
            var buffer = vImage_Buffer(data: bytes, height: vImagePixelCount(height),
                                       width: vImagePixelCount(width), rowBytes: width * 4)
            var source = buffer
            return vImageUnpremultiplyData_RGBA8888(&source, &buffer, vImage_Flags(kvImageNoFlags)) == kvImageNoError
        }

        func paint(into bytes: UnsafeMutableRawPointer, fonts: CaptionFonts) -> Bool {
            guard let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let cg = CGContext(data: bytes, width: width, height: height, bitsPerComponent: 8,
                                     bytesPerRow: width * 4, space: space,
                                     bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue)
            else { return false }
            cg.translateBy(x: 0, y: CGFloat(height))
            cg.scaleBy(x: 1, y: -1)
            cg.setShouldSmoothFonts(false)
            cg.setShouldAntialias(true)
            cg.setShouldSubpixelPositionFonts(true)
            if let background {
                let cap = 6
                let radius = min(CGFloat(cap), CGFloat(height) / 12)
                cg.saveGState()
                cg.setFillColor(ink(background))
                if height > 2 * cap {
                    cg.setBlendMode(.copy)
                    cg.fill(CGRect(x: 0, y: cap, width: width, height: height - 2 * cap))
                    cg.setBlendMode(.normal)
                    cg.clip(to: [CGRect(x: 0, y: 0, width: width, height: cap),
                                 CGRect(x: 0, y: height - cap, width: width, height: cap)])
                }
                cg.addPath(CGPath(roundedRect: CGRect(x: 0, y: 0, width: width, height: height),
                                  cornerWidth: radius, cornerHeight: radius, transform: nil))
                cg.fillPath()
                cg.restoreGState()
            }
            let font = fonts.primaryFont(for: self)
            for (index, line) in lines.enumerated() {
                draw(line, at: index, font: font, rgba: color, shrink: fit, in: cg)
            }
            if let secondary {
                draw(secondary, at: lines.count, font: face(at: lineHeight * 0.85),
                     rgba: secondaryColor, shrink: true, in: cg)
            }
            return true
        }

        func ink(_ rgba: UInt32) -> CGColor {
            func component(_ shift: Int) -> CGFloat { CGFloat(rgba >> shift & 255) / 255 }
            return CGColor(srgbRed: component(24), green: component(16), blue: component(8), alpha: component(0))
        }

        func face(at requested: CGFloat) -> CTFont {
            let points = min(256, max(1, requested))
            let base = CTFontCreateUIFontForLanguage(mono ? .userFixedPitch : .system, points, nil)
                ?? CTFontCreateWithName((mono ? "Menlo" : "Helvetica Neue") as CFString, points, nil)
            let weights: [CGFloat] = [-0.8, -0.6, -0.4, 0, 0.23, 0.3, 0.4, 0.56, 0.62]
            let position = (min(900, max(100, weight)) - 100) / 100
            let i = min(7, Int(position))
            let trait = weights[i] + (weights[i + 1] - weights[i]) * (position - CGFloat(i))
            let attributes: [CFString: Any] = [
                kCTFontTraitsAttribute: [kCTFontWeightTrait: trait],
                kCTFontFeatureSettingsAttribute: [[
                    kCTFontFeatureTypeIdentifierKey: kNumberSpacingType,
                    kCTFontFeatureSelectorIdentifierKey: kMonospacedNumbersSelector,
                ]],
            ]
            let descriptor = CTFontDescriptorCreateWithAttributes(attributes as CFDictionary)
            return CTFontCreateCopyWithAttributes(base, points, nil, descriptor)
        }

        func draw(_ text: String, at index: Int, font: CTFont, rgba: UInt32, shrink: Bool, in cg: CGContext) {
            guard !text.isEmpty else { return }
            let attributes: [NSAttributedString.Key: Any] = [
                NSAttributedString.Key(kCTFontAttributeName as String): font,
                NSAttributedString.Key(kCTForegroundColorFromContextAttributeName as String): true,
            ]
            func shape(_ string: String) -> CTLine {
                CTLineCreateWithAttributedString(NSAttributedString(string: string, attributes: attributes))
            }
            let stroke = shadow ? min(lineHeight / 12, readout ? 9 : 4) : 0
            let inset = min(CGFloat(width) / 4, background == nil ? 2 + stroke : lineHeight * 0.22)
            let available = CGFloat(width) - 2 * inset
            var line = shape(String(text.prefix(180)))
            let advance = CTLineGetTypographicBounds(line, nil, nil, nil)
            if !shrink && advance * 0.62 > available {
                let token = shape("…")
                line = CTLineCreateTruncatedLine(line, available / 0.62, .end, token) ?? token
            }
            let bounds = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds)
            guard !bounds.isEmpty else { return }
            let scale = min(1, available / bounds.width, (lineHeight * 0.95 - stroke) / bounds.height)
            let x = switch align {
            case "left": inset - bounds.minX * scale
            case "right": CGFloat(width) - inset - bounds.maxX * scale
            default: CGFloat(width) / 2 - bounds.midX * scale
            }
            let center = CGFloat(height) - (CGFloat(index) + 0.5) * lineHeight
            cg.saveGState()
            defer { cg.restoreGState() }
            cg.translateBy(x: x, y: center - bounds.midY * scale)
            cg.scaleBy(x: scale, y: scale)
            cg.textMatrix = .identity
            cg.setFillColor(ink(rgba))
            if shadow {
                cg.setShadow(offset: CGSize(width: 0, height: -2), blur: readout ? 18 : 11, color: ink(0x02070ef2))
                cg.setLineJoin(.round)
                cg.setLineWidth(stroke / scale)
                cg.setStrokeColor(ink(readout ? 0x000d17c7 : 0x030a118c))
                cg.setTextDrawingMode(.stroke)
                cg.textPosition = .zero
                CTLineDraw(line, cg)
                cg.setShadow(offset: .zero, blur: 0, color: nil)
            }
            cg.setTextDrawingMode(.fill)
            cg.textPosition = .zero
            CTLineDraw(line, cg)
        }
    }
}
