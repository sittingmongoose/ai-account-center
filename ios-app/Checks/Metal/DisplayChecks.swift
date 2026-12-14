import Foundation

@main
enum DisplayChecks {
    static let signature = #"{"mode":"duo","angle":105,"hinge":0.55,"heightMm":157,"stripMm":1.57}"#
    static func request(_ geometry: String = signature, replay: Int = 1, reduced: Bool = false, ambience: Bool = false) -> String {
        let layout = #"{"config":\#(geometry),"size":{"width":610,"height":820,"top":100,"bottom":700}}"#
        let data: [String: Any] = [
            "version": 1, "layout": layout, "resolution": "auto", "duration": 2150, "replay": replay,
            "reduced": reduced, "fast": true, "live": true, "intro": false, "effects": true,
            "cinematic": true, "hdr": true, "intensity": 1, "tracking": false, "dark": true, "ambience": ambience
        ]
        return String(decoding: try! JSONSerialization.data(withJSONObject: data), as: UTF8.self)
    }

    static func envelope(_ operation: String, _ data: String = "", id: Any = 1) -> LandscapeMessage? {
        LandscapeMessage(["action": "metal", "operation": operation, "generation": id, "payload": data])
    }

    static func main() {
        let press = #"{"x":0.42,"y":0.51,"id":13,"pressedAt":185.312}"#
        precondition(envelope("press", press)?.point?.pressedAt == 185.312)
        precondition(envelope("point", press)?.point?.pressedAt == 185.312)
        precondition(envelope("press", #"{"x":0.42,"y":0.51,"id":13}"#) == nil)
        precondition(envelope("press", #"{"x":-0.42,"y":0.51,"id":13,"pressedAt":18}"#) == nil)
        let plan = envelope("plan", request())!.plan!
        precondition(plan.hinge == 0.55 && plan.gap == 0.01 && plan.resolution == .auto)
        precondition(envelope("layout", request()) == nil)
        let flat = envelope("plan", request(signature.replacingOccurrences(of: "duo", with: "flat")))!.plan!
        precondition(flat.hinge == nil && flat.gap == 0)
        for bad in [":0", ":0.99", ":-1", ":0.001"] {
            let invalid = request(signature.replacingOccurrences(of: ":0.55", with: bad))
            precondition(envelope("plan", invalid) == nil)
        }
        for bad: Any in [0, -1, true, 1.1, Double.infinity, Double.nan, "1", 9_007_199_254_740_992] {
            precondition(envelope("open", id: bad) == nil)
        }
        precondition(envelope("point", #"{"id":1,"x":0.1,"y":1}"#)?.point?.x == 0.1)
        precondition(envelope("point", #"{"id":1,"x":0.1,"y":-1}"#) == nil)
        precondition(envelope("control", String(repeating: "{}", count: 4097)) == nil)
        precondition(envelope("set", String(repeating: "{}", count: 3_145_729)) == nil)
        var candidate: [String: Any] = ["action": "metal", "operation": "prepare", "payload": "{}", "generation": 1, "serial": 73]
        precondition(LandscapeMessage(candidate)?.serial == 73)
        for bad: Any in [0, -1, true, 1.1, Double.infinity, Double.nan, "1", 9_007_199_254_740_992] {
            candidate["serial"] = bad
            precondition(LandscapeMessage(candidate) == nil)
        }
        precondition(envelope("prepare", "{}") == nil)
        precondition(envelope("restart") != nil && envelope("quit") == nil)
        precondition(envelope("pause", "1") == nil)
        var current = PresentationEpoch()
        func keepDrawing() -> Bool {
            current.needsFrame(changing: false, live: false, tracking: false, pending: false)
        }
        let first = current.token
        precondition(!current.visible)
        precondition(!current.presented(first, at: 0))
        precondition(!current.presented(first, at: .infinity))
        precondition(keepDrawing())
        precondition(!current.visible)
        precondition(current.presented(first, at: 0.45))
        precondition(!current.presented(first, at: 0.46))
        precondition(!keepDrawing())
        precondition(current.needsFrame(changing: false, live: false, tracking: false, pending: false, refining: true))
        precondition(current.visible)
        current.invalidate()
        let second = current.token
        precondition(!current.visible && first != second)
        precondition(!current.presented(first, at: 0.47))
        precondition(!current.visible)
        current.invalidate()
        precondition(!current.presented(second, at: 0.48))
        precondition(!current.visible)
        precondition(keepDrawing())
        precondition(!current.presented(current.token, at: 0))
        precondition(keepDrawing())
        precondition(current.presented(current.token, at: 0.49))
        precondition(!keepDrawing())
        precondition(current.visible)
        var limit = DisplayHighlightLimit()
        for n in 1...72 {
            limit.update(available: 2.2, intensity: 1, delta: 1000 / 120.0)
            precondition(abs(limit.value - (1 + 1.2 * Double(n) / 72)) < 1e-8)
        }
        limit.update(available: 1.31, intensity: 1, delta: 1)
        precondition(limit.value == 1.31 && !limit.changing)
        for _ in 0..<20 { limit.update(available: 12, intensity: 1, delta: 1000) }
        precondition(limit.value == 1600.0 / 203.0)
        limit.update(available: .nan, intensity: 1, delta: 0)
        precondition(limit.value == 1)
        var moving = DisplayBudget()
        for sample in 1...100 { moving.sample(sample, 6.62, fps: 120, thermal: .nominal) }
        precondition(moving.ratio == 1)
        for sample in 101...107 { moving.sample(sample, 7.18, fps: 120, thermal: .nominal) }
        precondition(moving.ratio == 0.92)
        for sample in 108...306 { moving.sample(sample, 6.4, fps: 120, thermal: .nominal) }
        precondition(moving.ratio == 0.92)
        for sample in 307...425 { moving.sample(sample, 5.4, fps: 120, thermal: .nominal) }
        precondition(moving.ratio == 0.92)
        moving.sample(426, 5.4, fps: 120, thermal: .nominal)
        precondition(moving.ratio == 1)
        var budget = DisplayBudget()
        for _ in 1...60 { budget.sample(1, 15, fps: 120, thermal: .nominal) }
        precondition(budget.ratio == 1)
        for n in 2...110 { budget.sample(n, 9.8, fps: 120, thermal: .nominal) }
        precondition(budget.ratio == 0.68)
        for n in 111...1200 { budget.sample(n, 3.2, fps: 120, thermal: .nominal) }
        precondition(budget.ratio == 1)
        budget.sample(1201, 3, fps: 120, thermal: .serious)
        precondition(budget.ratio == 0.84)
        budget.sample(1202, 3, fps: 120, thermal: .critical)
        precondition(budget.ratio == 0.68)
        var severe = DisplayBudget()
        for n in 1...2 { severe.sample(n, 16, fps: 120, thermal: .nominal) }
        severe.sample(3, 6.2, fps: 120, thermal: .nominal)
        precondition(severe.ratio == 1)
        for n in 4...5 { severe.sample(n, 11.2, fps: 120, thermal: .nominal) }
        precondition(severe.ratio == 1)
        severe.sample(6, 18, fps: 120, thermal: .nominal)
        precondition(severe.ratio == 0.76)
        for n in 7...10 { severe.sample(n, 18, fps: 120, thermal: .nominal) }
        precondition(severe.ratio == 0.76)
        for n in 11...13 { severe.sample(n, 13, fps: 120, thermal: .nominal) }
        precondition(severe.ratio == 0.6)
        var late = DisplayBudget()
        for n in 1...10 { late.sample(n, 5.2, frameMs: 20, fps: 120, thermal: .nominal) }
        precondition(late.ratio == 1)
        for n in 11...12 { late.sample(n, 9.6, frameMs: 10.4, fps: 120, thermal: .nominal) }
        precondition(late.ratio == 1)
        late.sample(13, 9.6, frameMs: 10.4, fps: 120, thermal: .nominal)
        precondition(late.ratio == 0.84)
        for n in 14...17 { late.sample(n, 8.2, frameMs: 9.1, fps: 120, thermal: .nominal) }
        precondition(late.ratio == 0.84)
        for n in 18...20 { late.sample(n, 8.2, frameMs: 9.1, fps: 120, thermal: .nominal) }
        precondition(late.ratio == 0.76)
        var entrance = DisplayBudget()
        for n in 1...3 { entrance.sample(n, 11.1, fps: 120, thermal: .nominal) }
        precondition(entrance.ratio == 0.76)
        for n in 4...160 { entrance.sample(n, 5.1, fps: 120, thermal: .nominal) }
        precondition(entrance.ratio == 0.84)
        let combined = request().replacingOccurrences(of: "\"auto\"", with: "\"adaptiveTemporal\"")
        precondition(envelope("plan", combined)!.plan?.resolution == .adaptiveTemporal)
        for method: DisplayPlan.Resolution in [.auto,.adaptiveTemporal] {
            var paced = DisplayBudget()
            paced.configure(method, fps: 120, after: 0)
            for i in 1...3 { paced.sample(i,11.1,fps:120,thermal:.nominal) }
            precondition(paced.ratio == 0.76)
            paced.configure(method, fps: 30, after: 3)
            precondition(paced.ratio == 1)
            for i in 4...300 { paced.sample(i,11.1,fps:30,thermal:.nominal) }
            paced.configure(method, fps: 120, after: 301)
            precondition(paced.ratio == 0.76 && paced.measured == 301)
            paced.configure(.native, fps: 120, after: 302)
            paced.configure(method, fps: 120, after: 303)
            precondition(paced.ratio == 1 && paced.measured == 303)
        }
        for next: DisplayPlan.Resolution in [.auto, .adaptiveTemporal] {
            var flight = DisplayBudget()
            flight.configure(.temporal, fps: 120, after: 0, at: 1)
            flight.configure(next, fps: 120, after: 0, at: 2)
            for n in 1...3 { flight.sample(n, 12, began: 1.99, fps: 120, thermal: .nominal) }
            precondition(flight.ratio == 1 && flight.measured == 3)
            flight.configure(next, fps: 120, after: 3, at: 2.3)
            for n in 4...6 { flight.sample(n, 12, began: 2, fps: 120, thermal: .nominal) }
            precondition(flight.ratio == 0.76 && flight.measured == 6)
            flight.configure(next, fps: 30, after: 6, at: 4)
            precondition(flight.ratio == 1)
            flight.configure(next, fps: 120, after: 6, at: 6)
            for n in 7...9 { flight.sample(n, 18, began: 5.99, fps: 120, thermal: .nominal) }
            precondition(flight.ratio == 0.76 && flight.measured == 9)
        }
        var warmed = DisplayBudget()
        for n in 1...40 { warmed.sample(n, 13, fps: 120, thermal: .serious) }
        precondition(warmed.ratio == 0.6)
        for n in 41...159 { warmed.sample(n, 4.95, fps: 120, thermal: .serious) }
        precondition(warmed.ratio == 0.6)
        warmed.sample(160, 4.95, fps: 120, thermal: .serious)
        precondition(warmed.ratio == 0.68)
        for n in 161...168 { warmed.sample(n, 12, fps: 120, thermal: .serious) }
        precondition(warmed.ratio == 0.6)
        for n in 169...766 { warmed.sample(n, 4.5, fps: 120, thermal: .serious) }
        precondition(warmed.ratio == 0.6)
        for n in 767...796 { warmed.sample(n, 4.5, fps: 120, thermal: .serious) }
        precondition(warmed.ratio == 0.68)
        var cooling = DisplayBudget()
        for n in 1...3 { cooling.sample(n, 9.6, frameMs: 10.4, fps: 120, thermal: .nominal) }
        precondition(cooling.ratio == 0.84)
        for n in 4...146 { cooling.sample(n, 4.0, fps: 120, thermal: .nominal) }
        for n in 147...180 { cooling.sample(n, 4.0, fps: 120, thermal: .serious) }
        for n in 181...299 { cooling.sample(n, 4.0, fps: 120, thermal: .fair) }
        precondition(cooling.ratio == 0.84)
        cooling.sample(300, 4.0, fps: 120, thermal: .fair)
        precondition(cooling.ratio == 0.92)
        for k in [8.6, 8.7, 8.8] {
            var fluctuating = DisplayBudget()
            var changes = 0
            for n in 1...7200 {
                let ratio = fluctuating.ratio
                let jitter = 1 + 0.03 * sin(Double(n) * 2.407)
                let cost = k * ratio * ratio * jitter
                fluctuating.sample(n, cost, frameMs: cost + 6, fps: 120, thermal: .serious)
                if fluctuating.ratio != ratio { changes += 1 }
            }
            precondition(fluctuating.ratio == 0.76 && changes <= 4)
            for n in 7201...7340 { fluctuating.sample(n, 4.0, fps: 120, thermal: .serious) }
            precondition(fluctuating.ratio == 0.84)
        }
        for mode in [DisplayPlan.Resolution.auto, .adaptiveTemporal] {
            for rest in [30, 60] {
                var switching = DisplayBudget()
                var changes = 0
                for cycle in 0..<24 {
                    let first = cycle * 750
                    switching.configure(mode, fps: 120, after: first)
                    if cycle > 0 { precondition(switching.ratio == 0.76) }
                    for frame in 1...600 {
                        let ratio = switching.ratio
                        let cost = 8.7 * ratio * ratio * (1 + 0.03 * sin(Double(first + frame) * 2.407))
                        switching.sample(first + frame, cost, frameMs: cost + 6, fps: 120, thermal: .serious)
                        if switching.ratio != ratio { changes += 1 }
                    }
                    switching.configure(mode, fps: rest, after: first + 600)
                    for frame in 601...750 {
                        switching.sample(first + frame, 5.0, fps: rest, thermal: .serious)
                    }
                }
                switching.configure(mode, fps: 120, after: 18000)
                precondition(switching.ratio == 0.76 && changes <= 4)
                for n in 18001...18140 { switching.sample(n, 4.0, fps: 120, thermal: .serious) }
                precondition(switching.ratio == 0.84)
            }
        }
        for k in [8.2, 8.28, 8.30, 8.32, 8.4, 8.7] {
            for seed: UInt32 in 0..<8 {
                var budget = DisplayBudget()
                var random = seed
                var changes = 0
                for frame in 1...36000 {
                    random = random &* 1664525 &+ 1013904223
                    let ratio = budget.ratio
                    let cost = k * ratio * ratio * (0.97 + 0.06 * Double(random) / 4294967296)
                    budget.sample(frame, cost, frameMs: cost + 6, fps: 120, thermal: .serious)
                    if budget.ratio != ratio { changes += 1 }
                }
                precondition(changes <= 4)
                if k == 8.2 { precondition(budget.ratio == 0.84) }
                if k >= 8.4 { precondition(budget.ratio == 0.76) }
            }
        }
        for period in [110, 210, 299, 400] {
            var burst = DisplayBudget()
            for frame in 1...3900 {
                let cost = frame <= 3000 && frame % period < 3 ? 12 : 5 * burst.ratio * burst.ratio
                burst.sample(frame, cost, frameMs: cost + 6, fps: 120, thermal: .nominal)
                if frame == 3270 { precondition(burst.ratio >= 0.68) }
            }
            precondition(burst.ratio == 1)
        }
        for k in [9.35, 9.7, 11.4, 12.1, 12.35] {
            for end in stride(from: 4000, through: 4550, by: 7) {
                var burst = DisplayBudget()
                var random = UInt32(end)
                let deadline = end + (k > 12.1 ? 640 : 420)
                for frame in 1...(end + 1000) {
                    random = random &* 1664525 &+ 1013904223
                    let ratio = burst.ratio
                    let cost = frame <= end && frame % 110 < 3 ? 12 : k * ratio * ratio * (0.97 + 0.06 * Double(random) / 4294967296)
                    burst.sample(frame, cost, frameMs: cost + 6, fps: 120, thermal: .serious)
                    if frame >= deadline { precondition(burst.ratio >= (k < 10 ? 0.76 : 0.68)) }
                }
            }
        }
        var slower = DisplayBudget()
        for n in 1...60 { slower.sample(n, 12, fps: 60, thermal: .nominal) }
        precondition(slower.ratio == 1)
        var sound = LandscapeAudioClock()
        let audible = DisplayPlan(json: request(ambience: true))!
        let replay = DisplayPlan(json: request(replay: 2, ambience: true))!
        let still = DisplayPlan(json: request(replay: 2, reduced: true, ambience: true))!
        precondition(sound.presented(audible, current: plan, at: 1, clock: 0, progress: 0) == nil)
        precondition(sound.presented(audible, current: audible, at: 0, clock: 4.5, progress: 1) == nil)
        precondition(sound.presented(audible, current: replay, at: 1, clock: 4.5, progress: 1) == nil)
        var samples = 0
        for n in 0...120 {
            let seconds = Double(n) / 120
            if sound.presented(audible, current: audible, at: 1 + seconds, clock: seconds, progress: seconds / 2.15) == true {
                samples += 1
            }
        }
        precondition(samples == 25)
        precondition(sound.presented(audible, current: audible, at: 1.9, clock: 4.5, progress: 1) == nil)
        precondition(sound.presented(replay, current: replay, at: 2.1, clock: 0, progress: 0) == true)
        precondition(sound.presented(replay, current: replay, at: 2.2, clock: 0, progress: 0) == nil)
        precondition(sound.presented(still, current: still, at: 2.3, clock: 0, progress: 1) == false)
        precondition(sound.presented(still, current: still, at: 2.4, clock: 0, progress: 1) == nil)
        precondition(sound.presented(still, current: still, at: 2.5, clock: 0, progress: 1, levels: [1, 0]) == false)
        precondition(sound.presented(still, current: still, at: 2.6, clock: 0, progress: 1, levels: [1, 0]) == nil)
        precondition(sound.presented(still, current: replay, at: 2.7, clock: 0, progress: 1, levels: [0, 0]) == nil)
        precondition(sound.presented(still, current: still, at: 2.8, clock: 0, progress: 1, levels: [0, 0]) == false)
        precondition(sound.presented(still, current: still, at: 2.81, clock: 0, progress: 1, levels: [0, 0], kind: "heat") == false)
        precondition(sound.presented(still, current: still, at: 2.82, clock: 0, progress: 1, levels: [0, 0], kind: "heat") == nil)
        precondition(sound.presented(still, current: still, at: 2.83, clock: 0, progress: 1, levels: [0, 0], kind: "skyline") == false)
        precondition(sound.presented(replay, current: replay, at: 2.84, clock: 0.39, progress: 0.218, kind: "stack") == true)
        precondition(sound.presented(replay, current: replay, at: 2.85, clock: 0.40, progress: 0.22, kind: "ring") == true)
        var clock = LandscapeClock()
        for n in 0...258 { clock.advance(plan, now: Double(n) * 1000 / 120, reset: false) }
        precondition(clock.progress == 1 && abs(clock.clock - 2.15) < 1e-8)
        clock.advance(plan, now: 80_000, reset: true)
        precondition(clock.delta == 0 && abs(clock.clock - 2.15) < 1e-8)
        clock.advance(DisplayPlan(json: request(replay: 2))!, now: 90_000, reset: false)
        precondition(clock.delta == 0 && clock.progress == 0 && clock.clock == 0)
        clock.advance(DisplayPlan(json: request(replay: 3, reduced: true))!, now: 100_000, reset: false)
        precondition(clock.progress == 1 && clock.clock == 0)
        print("Metal messages, atomic layout, HDR limits, pacing and replay passed")
    }
}
