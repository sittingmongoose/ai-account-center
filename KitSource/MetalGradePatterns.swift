import Foundation

enum GradeFailure: Error {
    case invalid(String), unavailable, encoding
}

struct GradeTrial: Sendable {
    enum Mode: String, Sendable { case bypass, graded }
    enum Panes: String, Sendable {
        case both, upper, lower

        func active(_ side: Int) -> Bool {
            self == .both || (side == 0 ? self == .upper : self == .lower)
        }
    }

    static let windows = [1, 2, 5, 10, 25, 50, 100]
    static let series: [Float] = [0.01, 0.18, 1, 2, 4, 8, 16, 32]
    static let prefix = "--duo-"
    static var requested: Bool { CommandLine.arguments.contains { $0.hasPrefix(prefix) } }

    let mode: Mode
    let panes: Panes
    let patterns: [String]
    let intensity: Double
    let hdr: Bool
    let cinematic: Bool
    let effects: Bool
    let dwell: Double
    let samples: [Double]
    let window: Float?
    let step: Int
    let full: Bool

    init(_ arguments: [String] = CommandLine.arguments) throws {
        var options = [String: String]()
        for argument in arguments where argument.hasPrefix(Self.prefix) {
            let pair = argument.dropFirst(Self.prefix.count).split(separator: "=", maxSplits: 1)
            guard pair.count == 2, options.updateValue(String(pair[1]), forKey: String(pair[0])) == nil
            else { throw GradeFailure.invalid("Expected one --duo-key=value per option") }
        }
        func take(_ name: String, _ fallback: String) -> String {
            options.removeValue(forKey: name) ?? fallback
        }
        func flag(_ name: String, _ fallback: Bool) throws -> Bool {
            switch take(name, fallback ? "1" : "0") {
            case "1": return true
            case "0": return false
            default: throw GradeFailure.invalid(name)
            }
        }
        guard let mode = Mode(rawValue: take("grade", "")),
              let panes = Panes(rawValue: take("panes", "both")),
              let intensity = Double(take("intensity", "0.8")), (0...1).contains(intensity),
              let dwell = Double(take("dwell", "3")), (1...600).contains(dwell),
              let step = Int(take("stride", "16")), [4, 8, 16, 32].contains(step)
        else { throw GradeFailure.invalid("grade, panes, intensity, dwell or stride") }
        self.mode = mode
        self.panes = panes
        self.intensity = intensity
        self.dwell = dwell
        self.step = step
        hdr = try flag("hdr", true)
        cinematic = try flag("cinematic", true)
        effects = try flag("effects", true)
        let raw = take("raw", "grid")
        guard ["grid", "full"].contains(raw) else { throw GradeFailure.invalid("raw") }
        full = raw == "full"
        let white = take("window", "peak")
        if white == "peak" { window = nil }
        else if let n = Float(white), (0...32).contains(n) { window = n }
        else { throw GradeFailure.invalid("window") }
        let times = try take("samples", "0.3,0.9").split(separator: ",", omittingEmptySubsequences: false).map {
            guard let value = Double($0), (0..<1).contains(value) else { throw GradeFailure.invalid("samples") }
            return value
        }
        guard (1...32).contains(times.count), times == times.sorted(), Set(times).count == times.count
        else { throw GradeFailure.invalid("samples must increase") }
        samples = times
        let names = ["black", "shadows", "grays", "middle", "diffuse", "white", "steps", "peak", "colors", "series"]
        let windows = Self.windows.map { "window\($0)" }
        var ordered = [String]()
        for entry in take("patterns", "black,shadows,grays,steps,colors,series,windows").split(separator: ",", omittingEmptySubsequences: false) {
            let name = String(entry)
            if name == "windows" { ordered += windows }
            else if names.contains(name) || windows.contains(name) { ordered.append(name) }
            else { throw GradeFailure.invalid("patterns") }
        }
        if try flag("reverse", false) { ordered.reverse() }
        guard (1...128).contains(ordered.count), options.isEmpty else { throw GradeFailure.invalid("pattern count or unknown option") }
        patterns = ordered
    }

    func patches(_ index: Int, width: Int, pane: Int, ceiling: Float) -> [GradePatch] {
        let name = patterns[index]
        var result = [GradePatch]()
        func row(_ colors: [SIMD3<Float>], _ row: Int = 0, of rows: Int = 1) {
            let y = pane * row / rows
            for (i, rgb) in colors.enumerated() {
                let x = width * i / colors.count
                result.append(GradePatch(x: x, y: y, width: width * (i + 1) / colors.count - x,
                                         height: pane * (row + 1) / rows - y, rgb: rgb))
            }
        }
        func grays(_ values: [Float]) {
            row(values.map { SIMD3<Float>(repeating: $0) })
        }
        switch name {
        case "black": grays([0])
        case "middle": grays([0.18])
        case "diffuse": grays([0.9])
        case "white": grays([1])
        case "peak": grays([ceiling])
        case "shadows": grays([0, 1/16384, 1/8192, 1/4096, 1/2048, 1/1024, 1/512, 1/256, 1/128, 0.01, 1/64, 1/32])
        case "grays": grays([0, 0.01, 0.03, 0.06, 0.12, 0.18, 0.25, 0.36, 0.5, 0.75, 0.9, 1])
        case "steps": grays((0...8).map { 1 + (ceiling - 1) * Float($0) / 8 })
        case "series": grays(Self.series)
        case "colors":
            let colors: [SIMD3<Float>] = [
                .zero, SIMD3(1, 0, 0), SIMD3(0, 1, 0), SIMD3(0, 0, 1),
                SIMD3(0, 1, 1), SIMD3(1, 0, 1), SIMD3(1, 1, 0), SIMD3(1, 1, 1)
            ]
            for (i, level) in [0.18, 1, ceiling].enumerated() {
                row(colors.map { $0 * level }, i, of: 3)
            }
        default:
            let area = Int(name.dropFirst(6))!
            let scale = (Double(area) / 100).squareRoot()
            let w = Int((Double(width) * scale).rounded())
            let h = Int((Double(pane) * scale).rounded())
            result.append(GradePatch(x: (width - w) / 2, y: (pane - h) / 2, width: w, height: h,
                                     rgb: SIMD3(repeating: window ?? ceiling)))
        }
        return result
    }
}

struct GradePatch: Sendable {
    let x, y, width, height: Int
    let rgb: SIMD3<Float>

    var fields: [String: Any] {
        ["rect": [x, y, width, height], "rgb": [rgb.x, rgb.y, rgb.z]]
    }
}

struct GradeHeadroom {
    private var limit = DisplayHighlightLimit()
    private var last: Double?
    private(set) var delta = 0.0
    var requested: Double { limit.target }
    var applied: Double { limit.value }
    var recovering: Bool { limit.changing }
    var input: Float {
        let f = Float(applied)
        return Double(f) > applied ? f.nextDown : f
    }
    var ceiling: Float { MetalFinish.halfLimit(input) }

    mutating func update(_ trial: GradeTrial, available: Double, at stamp: Double) {
        delta = min(65, max(0, (stamp - (last ?? stamp)) * 1000))
        last = stamp
        limit.update(available: available, intensity: trial.hdr ? trial.intensity : 0, ceiling: nil, delta: delta)
    }
}
