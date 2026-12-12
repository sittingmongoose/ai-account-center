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
