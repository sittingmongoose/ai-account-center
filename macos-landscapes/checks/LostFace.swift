import Foundation
import simd

extension Checks {
    private static let seat = 550.0
    private static let heads: [(name: String, path: @Sendable (Double) -> SIMD3<Double>)] = [
        ("still", { _ in SIMD3(20, 10, seat) }),
        ("circle", { t in SIMD3(130 * sin(t * 2 * .pi / 1.6), 130 * cos(t * 2 * .pi / 1.6), seat) }),
        ("sway", { t in SIMD3(100 * sin(t * 2 * .pi / 1.5), 0, seat) }),
        ("lean", { t in SIMD3(0, 0, seat - 90 * sin(t * 2 * .pi / 2.4)) }),
    ]

    private static func seen(_ place: SIMD3<Double>) -> MacFace {
        let focal = 880.0 / tan(68 * Double.pi / 360)
        let x = 880 + place.x * focal / place.z, y = 590 + place.y * focal / place.z, gap = 63 * focal / place.z
        return MacFace(CGPoint(x: x - gap / 2, y: y), CGPoint(x: x + gap / 2, y: y),
                       width: 1760, height: 1328, lowerFace: CGPoint(x: x, y: y - 73 * focal / place.z))!
    }

    private static func track(_ hz: Int, _ path: (Double) -> SIMD3<Double>, without lost: Range<Int> = 0..<0) -> [Int: SIMD3<Float>] {
        var pose = MacWebcamPose(), places = [Int: SIMD3<Float>]()
        for i in 0..<(6 * hz) where !lost.contains(i) {
            let time = Double(i) / Double(hz)
            places[i] = pose.update(seen(path(time)), at: time).map { $0.center * 1000 }
        }
        return places
    }

    static func lostFace() {
        for hz in [30, 60] {
            let short = 1...(hz / 10), long = [hz / 4, hz, 2 * hz]
            for (name, path) in heads {
                let whole = track(hz, path)
                let fastest = (2 * hz..<6 * hz).map { simd_distance(whole[$0]!, whole[$0 - 1]!) * Float(hz) }.max()!
                var apart: Float = 0, late: Float = 0, rush: Float = 0
                for lost in short { for start in 0..<6 {
                    let first = 3 * hz + start * hz / 7, back = first + lost
                    let places = track(hz, path, without: first..<back)
                    let shown = places[back] == nil ? back + 1 : back
                    precondition((shown == back) == (Double(lost + 1) / Double(hz) < MacMotionSequence.longestStep), "Only a long gap makes the first face wait for the second")
                    apart = max(apart, simd_distance(places[shown]!, whole[shown]!))
                    for i in (back + hz / 4)..<(6 * hz) { late = max(late, simd_distance(places[i]!, whole[i]!)) }
                    rush = max(rush, simd_distance(places[shown]!, places[first - 1]!) * Float(hz) / Float(shown - first + 1))
                } }
                print("Lost face", hz, name, "short gap: mm apart", apart, "after 250 ms", late, "mm/s", rush, "of", fastest)
                precondition(apart < 16 && late < 7, "The head was not followed on through a short gap")
                precondition(rush <= 1.1 * fastest, "The head was carried faster than it moved")
                for lost in short { for faces in 1...2 {
                    let first = 3 * hz, back = first + lost, strangers = back..<(back + faces)
                    let away = SIMD3<Double>(path(Double(first) / Double(hz)).x > 0 ? -240 : 240, 0, 0)
                    let elsewhere = track(hz, { path($0) + (strangers.contains(Int(($0 * Double(hz)).rounded())) ? away : .zero) }, without: first..<back)
                    precondition(strangers.allSatisfy { simd_distance(elsewhere[$0] ?? elsewhere[first - 1]!, elsewhere[first - 1]!) < 0.01 }, "Another face was followed at once")
                    precondition(simd_distance(elsewhere[6 * hz - 1]!, whole[6 * hz - 1]!) < 6.5, "The viewer was not found again after another face")
                } }
                let gone = 3 * hz, other = gone + short.upperBound
                let moved = track(hz, { SIMD3($0 * Double(hz) < Double(gone) ? 0 : 130, 0, seat) }, without: gone..<other)
                for i in (other + 1)..<(6 * hz) {
                    precondition(simd_distance(moved[i]!, moved[i - 1] ?? moved[gone - 1]!) * Float(hz) < 905, "A place no head reaches in that time was taken at once")
                }
                precondition(simd_distance(moved[6 * hz - 1]!, track(hz) { _ in SIMD3(130, 0, seat) }[6 * hz - 1]!) < 6.5, "The new place was never reached")
                var speed: Float = 0, end: Float = 0
                for lost in long { for start in 0..<3 {
                    let first = 2 * hz + start * hz / 7, back = first + lost
                    let places = track(hz, path, without: first..<back), held = places[first - 1]!
                    precondition(places[back] == nil, "The first face after a long gap already counted as a reading")
                    for i in (back + 1)..<(6 * hz) { speed = max(speed, simd_distance(places[i]!, places[i - 1] ?? held) * Float(hz)) }
                    end = max(end, simd_distance(places[6 * hz - 1]!, whole[6 * hz - 1]!))
                } }
                print("Lost face", hz, name, "long gap: mm/s", speed, "mm apart at the end", end)
                precondition(speed < 905 && end < 6.5, "The return after a long gap was a jump")
            }
        }
    }
}
