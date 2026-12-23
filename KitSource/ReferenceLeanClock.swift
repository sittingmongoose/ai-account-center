import Foundation

struct LeanPath: Sendable {
    let seat: [Float]
    let origin: SIMD3<Float>
    let nearing: SIMD3<Float>

    init?(_ config: [String: String], origin: SIMD3<Float>) {
        guard let raw = config["LANDSCAPE_LEAN"] else { return nil }
        let values = raw.split(separator: ",", omittingEmptySubsequences: false)
        seat = values.compactMap { Float($0) }
        guard seat.count >= 3, seat.allSatisfy(\.isFinite) else { return nil }
        if config["LANDSCAPE_LEAN_CLOCK"] == "reference" {
            guard config["LANDSCAPE_LAB"] == "1", values.count == seat.count, seat.count <= 4 else { return nil }
        }
        self.origin = origin
        let sight = SIMD3(0, seat[1], seat[2]), distance = (sight * sight).sum().squareRoot()
        nearing = config["LANDSCAPE_LAB"] == "1" && seat.count > 4 && distance > 0 ? sight * (seat[4] / distance) : .zero
    }

    func offset(_ t: Float) -> SIMD3<Float> {
        let lift = seat.count < 4 ? 0 : seat[3] * sin(t * 0.9)
        let x = seat[0] * sin(t * 1.24)
        let part = min(1, max(0, (t - 4) / 3))
        return SIMD3(x - origin.x, seat[1] - origin.y + lift, seat[2] - origin.z - lift * 0.6) - nearing * (part * part * (3 - 2 * part))
    }
}

struct ReferenceLeanClock {
    static let rate = 30.0
    static let delay = 0.107
    let start: TimeInterval
    private var next = 0
    private(set) var delivered = 0
    var missed: Int { next - delivered }

    init(start: TimeInterval) {
        self.start = start
    }

    func record(into row: inout [String: Any]) {
        row["seatClock"] = "reference"
        row["referenceHz"] = Self.rate
        row["referenceDelayMs"] = Self.delay * 1000
        row["referenceDelivered"] = delivered
        row["referenceMissed"] = missed
    }

    mutating func capture(at now: TimeInterval) -> TimeInterval? {
        guard now >= start, let nearest = Int(exactly: ((now - start) * Self.rate).rounded()) else { return nil }
        let at = start + Double(nearest) / Self.rate
        let tick = at > now ? nearest - 1 : nearest
        guard tick >= next && tick < Int.max else { return nil }
        next = tick + 1
        delivered += 1
        return start + Double(tick) / Self.rate - Self.delay
    }
}
