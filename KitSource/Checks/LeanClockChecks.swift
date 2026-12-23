import Foundation

@main
struct LeanClockChecks {
    static func main() {
        let fold = SIMD3<Float>(0, 260, 350)
        let panel = SIMD3<Float>(0, 0, 550)
        let input = ["LANDSCAPE_LEAN": "65,400,450,24", "LANDSCAPE_LEAN_CLOCK": "reference", "LANDSCAPE_LAB": "1"]
        let path = LeanPath(input, origin: fold)!
        let flat = LeanPath(input, origin: panel)!
        precondition(path.offset(0) == SIMD3(0, 140, 100))
        precondition(flat.offset(0) == SIMD3(0, 400, -100))
        for i in -4..<39000 {
            let t = Float(i) / 30
            let lift: Float = 24 * sin(t * 0.9)
            let expected = SIMD3<Float>(65 * sin(t * 1.24), 140 + lift, 100 - lift * 0.6)
            precondition(path.offset(t) == expected)
            let difference = flat.offset(t) + panel - (expected + fold)
            precondition(abs(difference.x) < 0.0001 && abs(difference.y) < 0.0001 && abs(difference.z) < 0.0001)
        }
        var config = input
        config["LANDSCAPE_LAB"] = nil
        precondition(LeanPath(config, origin: fold) == nil)
        config["LANDSCAPE_LEAN_CLOCK"] = "camera"
        precondition(LeanPath(config, origin: fold)!.offset(0.7) == path.offset(0.7))
        config["LANDSCAPE_LEAN_CLOCK"] = nil
        precondition(LeanPath(config, origin: fold)!.offset(-0.1) == path.offset(-0.1))
        config = input
        for invalid in ["", "0,1", "1,,2,3", "1,2,3,", "1,2,3,4,5", "0,1,inf", "1,2,3,nan", "bad,1,2,3"] {
            config["LANDSCAPE_LEAN"] = invalid
            precondition(LeanPath(config, origin: fold) == nil)
        }
        config["LANDSCAPE_LEAN"] = "0,260,350"
        precondition(LeanPath(config, origin: fold)!.offset(2) == .zero)
        config["LANDSCAPE_LEAN_CLOCK"] = nil
        config["LANDSCAPE_LEAN"] = "65,300,400,24"
        let steady = LeanPath(config, origin: fold)!
        config["LANDSCAPE_LEAN"] = "65,300,400,24,150"
        let nearing = LeanPath(config, origin: fold)!
        for i in 0..<600 {
            let t = Float(i) / 30
            let step = nearing.offset(t) - steady.offset(t)
            let part = min(1, max(0, (t - 4) / 3))
            let mm = 150 * part * part * (3 - 2 * part)
            precondition(abs(step.x) < 0.001 && abs(step.y + mm * 0.6) < 0.001 && abs(step.z + mm * 0.8) < 0.001)
        }
        config["LANDSCAPE_LEAN"] = "0,300,400,0,150"
        let held = LeanPath(config, origin: fold)!
        precondition(held.offset(0) == SIMD3(0, 40, 50) && held.offset(4) == held.offset(0))
        precondition(held.offset(7) == held.offset(90) && held.offset(7) != held.offset(4))
        config["LANDSCAPE_LAB"] = nil
        precondition(LeanPath(config, origin: fold)!.offset(9) == SIMD3(0, 40, 50))
        for origin in [0.0, 112.6, 436_350.666, 9_135_361.835] {
            for display in [30, 60, 90, 120] {
                var clock = ReferenceLeanClock(start: origin)
                precondition(clock.capture(at: origin - 1) == nil)
                precondition(clock.capture(at: .nan) == nil)
                precondition(clock.capture(at: .infinity) == nil)
                for frame in 0..<(display * 1_300) {
                    let now = origin + Double(frame) / Double(display)
                    let pose = clock.capture(at: now)
                    if frame.isMultiple(of: display / 30) {
                        precondition(pose != nil)
                        precondition(abs(now - pose! - 0.107) < 0.00000001)
                    } else {
                        precondition(pose == nil)
                    }
                    precondition(clock.capture(at: now) == nil)
                }
                precondition(clock.delivered == 39_000 && clock.missed == 0)
            }
            var clock = ReferenceLeanClock(start: origin)
            let due = origin + 1.0 / 30.0
            precondition(clock.capture(at: origin) != nil)
            precondition(clock.capture(at: due.nextDown) == nil)
            precondition(clock.capture(at: due) != nil)
            precondition(clock.capture(at: origin) == nil)
            let delayed = clock.capture(at: origin + 0.309)
            precondition(delayed != nil && abs(delayed! - origin - 0.193) < 0.00000001)
            precondition(clock.delivered == 3 && clock.missed == 7)
            precondition(clock.capture(at: origin + 0.320) == nil)
            precondition(clock.capture(at: origin + 10.0 / 30.0) != nil)
            precondition(clock.delivered == 4 && clock.missed == 7)
            var log: [String: Any] = ["sensor": 30]
            clock.record(into: &log)
            precondition(log["sensor"] as? Int == 30 && log["seatClock"] as? String == "reference")
            precondition(log["referenceHz"] as? Double == 30 && log["referenceDelayMs"] as? Double == 107)
            precondition(log["referenceDelivered"] as? Int == 4 && log["referenceMissed"] as? Int == 7)
        }
        print("PASS reference lean clock at 30, 60, 90 and 120 Hz, including stalls and repeats")
    }
}
