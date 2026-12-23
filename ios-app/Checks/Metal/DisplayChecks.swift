import Foundation

@main
enum DisplayChecks {
    static let signature = #"{"mode":"duo","angle":105,"hinge":0.55,"heightMm":157,"stripMm":1.57}"#
    static func request(_ geometry: String = signature, replay: Int = 1, reduced: Bool = false, ambience: Bool = false,
                        hdr: Bool = true, intensity: Double = 1, ceiling: Any? = nil) -> String {
        let layout = #"{"config":\#(geometry),"size":{"width":610,"height":820,"top":100,"bottom":700}}"#
        var data: [String: Any] = [
            "version": 1, "layout": layout, "resolution": "auto", "duration": 2150, "replay": replay,
            "reduced": reduced, "fast": true, "live": true, "intro": false, "effects": true,
            "cinematic": true, "hdr": hdr, "intensity": intensity, "tracking": false, "dark": true, "ambience": ambience
        ]
        data["hdrCeiling"] = ceiling
        return String(decoding: try! JSONSerialization.data(withJSONObject: data), as: UTF8.self)
    }

    struct UncappedHighlightLimit {
        private(set) var value = 1.0
        private var target = 1.0
        private var remaining = 0.0

        var changing: Bool { remaining > 0 }

        mutating func update(available: Double, intensity: Double, delta: Double) {
            let limit = available.isFinite ? min(1600.0 / 203.0, max(1, available)) : 1
            let next = 1 + (limit - 1) * min(1, max(0, intensity))
            if next != target {
                target = next
                remaining = target > value ? 600 : 0
            }
            let elapsed = min(100, max(0, delta))
            if remaining > elapsed {
                value += (target - value) * elapsed / remaining
                remaining -= elapsed
            } else {
                value = target
                remaining = 0
            }
        }
    }

    static func highlightCeilings() {
        let cold = 3.005315065383911
        let hot = 1.2106564044952393
        let frame = 1000 / 120.0
        precondition(DisplayHighlightLimit.peak == 1600.0 / 203.0)
        precondition(DisplayPlan(json: request())!.hdrCeiling == nil)
        precondition(DisplayPlan(json: request(ceiling: NSNull()))!.hdrCeiling == nil)
        for valid: Double in [1, 1.6, 2, 7.88] {
            precondition(envelope("plan", request(ceiling: valid))?.plan?.hdrCeiling == valid)
        }
        for invalid: Any in [0, 0.5, 0.999, -2, 7.89, 8, 100, "2", true] {
            precondition(DisplayPlan(json: request(ceiling: invalid)) == nil)
            precondition(envelope("plan", request(ceiling: invalid)) == nil)
        }

        let open = DisplayPlan(json: request(intensity: 0.8))!
        var today = DisplayHighlightLimit()
        for _ in 0..<90 { today.update(available: cold, plan: open, delta: frame) }
        precondition(today.value == 2.604252052307129 && !today.changing)
        today.update(available: hot, plan: open, delta: frame)
        precondition(today.value == 1.1685251235961913 && !today.changing)

        for ceiling in [2.0, 1.6] {
            let plan = DisplayPlan(json: request(intensity: 0.8, ceiling: ceiling))!
            let needed = 1 + (ceiling - 1) / 0.8
            var limit = DisplayHighlightLimit()
            var reference = UncappedHighlightLimit()
            var rising = 0
            for _ in 0..<90 {
                limit.update(available: cold, plan: plan, delta: frame)
                reference.update(available: needed, intensity: 0.8, delta: frame)
                precondition(abs(limit.value - reference.value) < 1e-12 && limit.changing == reference.changing)
                precondition(limit.value <= ceiling)
                if limit.changing { rising += 1 }
            }
            precondition(rising == 72 && limit.value == ceiling && limit.target == ceiling && !limit.changing)
            limit.update(available: hot, plan: plan, delta: frame)
            precondition(limit.value == 1.1685251235961913 && !limit.changing)
            limit.update(available: 1.21, plan: plan, delta: frame)
            precondition(limit.value == 1 + (1.21 - 1) * 0.8)
            precondition(abs(limit.value - 1.17) < 0.0025 && !limit.changing)
            var recovering = UncappedHighlightLimit()
            for _ in 0..<90 { recovering.update(available: 1.21, intensity: 0.8, delta: frame) }
            rising = 0
            for _ in 0..<90 {
                limit.update(available: cold, plan: plan, delta: frame)
                recovering.update(available: needed, intensity: 0.8, delta: frame)
                precondition(abs(limit.value - recovering.value) < 1e-12 && limit.changing == recovering.changing)
                precondition(limit.value <= ceiling)
                if limit.changing { rising += 1 }
            }
            precondition(rising == 72 && limit.value == ceiling)

            let below: [Double] = [Double.nan, -Double.infinity, -1, 0, 0.5, 1, 1.0001, hot, 1.21, 1.5, needed - 0.25, needed - 1e-9, needed]
            let steps: [Double] = [0, 1, frame, 16.7, 65, 150]
            var follow = UncappedHighlightLimit()
            var held = DisplayHighlightLimit()
            var random: UInt32 = 17
            var available = 1.0
            for _ in 0..<20_000 {
                random = random &* 1664525 &+ 1013904223
                if random >> 29 == 0 { available = below[Int(random >> 8) % below.count] }
                let delta = steps[Int(random >> 4) % steps.count]
                follow.update(available: available, intensity: 0.8, delta: delta)
                held.update(available: available, plan: plan, delta: delta)
                precondition(held.value == follow.value && held.changing == follow.changing)
            }

            var switching = DisplayHighlightLimit()
            for _ in 0..<90 { switching.update(available: cold, plan: open, delta: frame) }
            switching.update(available: cold, plan: plan, delta: frame)
            precondition(switching.value == ceiling && !switching.changing)
            var released = UncappedHighlightLimit()
            for _ in 0..<90 { released.update(available: needed, intensity: 0.8, delta: frame) }
            for _ in 0..<90 {
                switching.update(available: cold, plan: open, delta: frame)
                released.update(available: cold, intensity: 0.8, delta: frame)
                precondition(switching.value == released.value && switching.changing == released.changing)
            }
            precondition(switching.value == 2.604252052307129)

            var standard = DisplayHighlightLimit()
            let dim = DisplayPlan(json: request(hdr: false, intensity: 0.8, ceiling: ceiling))!
            for _ in 0..<90 { standard.update(available: cold, plan: dim, delta: frame) }
            precondition(standard.value == 1 && standard.target == 1 && !standard.changing)
        }

        let availableSweep: [Double] = [Double.nan, -Double.infinity, Double.infinity, -1, 0, 0.5, 1, 1.0001, hot, 1.21, 1.5,
                                        1.75, 2, 2.25, 2.5, cold, 4, 1600.0 / 203.0, 8, 12]
        let intensitySweep: [Double] = [Double.nan, -0.5, 0, 0.25, 0.5, 0.8, 1, 1.5]
        let deltaSweep: [Double] = [-5, 0, 1, frame, 16.7, 33.4, 65, 100, 150]
        var baseline = UncappedHighlightLimit()
        var unset = DisplayHighlightLimit()
        var atPeak = DisplayHighlightLimit()
        var random: UInt32 = 2026
        var available = 1.0
        var intensity = 1.0
        var requested = 0
        for _ in 0..<60_000 {
            random = random &* 1664525 &+ 1013904223
            if random >> 28 == 0 { available = availableSweep[Int(random >> 8) % availableSweep.count] }
            if random >> 28 == 1 { intensity = intensitySweep[Int(random >> 12) % intensitySweep.count] }
            let delta = deltaSweep[Int(random >> 4) % deltaSweep.count]
            baseline.update(available: available, intensity: intensity, delta: delta)
            unset.update(available: available, intensity: intensity, ceiling: nil, delta: delta)
            atPeak.update(available: available, intensity: intensity, ceiling: DisplayHighlightLimit.peak, delta: delta)
            precondition(unset.value == baseline.value && unset.changing == baseline.changing)
            precondition(atPeak.value == baseline.value && atPeak.changing == baseline.changing && atPeak.target == unset.target)
            if (0...1).contains(intensity) {
                let bounded = available.isFinite ? min(1600.0 / 203.0, max(1, available)) : 1
                precondition(unset.target == 1 + (bounded - 1) * intensity)
                requested += 1
            }
        }
        precondition(requested > 30_000)
    }

    static func presentationCadence() {
        let sawtooth = [5.8, 6.0, 6.1, 6.2, 6.4, 6.8, 7.2, 7.4, 7.5, 7.6,
                        8.2, 8.8, 9.4, 10.2, 10.9, 11.6, 12.2, 12.6, 12.8, 5.9]
        var skipping = DisplayBudget()
        var smooth = DisplayBudget()
        for n in 1...160 {
            let gpu = sawtooth[(n - 1) % 20]
            let frame = gpu + 3.4
            skipping.sample(n, gpu, frameMs: frame, fps: 60, thermal: .nominal)
            smooth.sample(n, gpu, frameMs: frame, fps: 60, thermal: .nominal)
            skipping.presentation(n, delayMs: 0.1, skipped: n % 20 == 0, fps: 60)
            smooth.presentation(n, delayMs: 0.1, skipped: false, fps: 60)
        }
        precondition(smooth.ratio == 1 && skipping.ratio == 0.92)

        var delayed = DisplayBudget()
        for n in 1...3 {
            delayed.sample(n, 12, frameMs: 15.6, fps: 60, thermal: .nominal)
            delayed.presentation(n, delayMs: 16.7, skipped: false, fps: 60)
        }
        precondition(delayed.ratio == 0.92)

        var glitch = DisplayBudget()
        for cycle in 0..<3 {
            for step in 1...62 {
                let n = cycle * 62 + step
                glitch.sample(n, 12, frameMs: 15.6, fps: 60, thermal: .nominal)
                glitch.presentation(n, delayMs: 0.2, skipped: step <= 2, fps: 60)
            }
        }
        precondition(glitch.ratio == 1)

        var cpuStall = DisplayBudget()
        for n in 1...20 {
            cpuStall.sample(n, 4, frameMs: 24, fps: 60, thermal: .nominal)
            cpuStall.presentation(n, skipped: true, fps: 60)
        }
        precondition(cpuStall.ratio == 1)

        var trialFail = DisplayBudget()
        for n in 1...3 { trialFail.sample(n, 18, frameMs: 21, fps: 60, thermal: .nominal) }
        precondition(trialFail.ratio == 0.84)
        for n in 4...171 {
            let gpu = n < 52 ? 11.0 : 6
            trialFail.sample(n, gpu, frameMs: gpu + 3.2, fps: 60, thermal: .nominal)
            trialFail.presentation(n, delayMs: 0.1, skipped: false, fps: 60)
        }
        precondition(trialFail.ratio == 0.92)
        for n in 172...343 {
            let gpu = sawtooth[(n - 172) % 20]
            trialFail.sample(n, gpu, frameMs: gpu + 3.4, fps: 60, thermal: .nominal)
            trialFail.presentation(n, delayMs: 0.1, skipped: n >= 196 && (n - 172) % 20 == 19, fps: 60)
        }
        precondition(trialFail.ratio == 0.84)
        for n in 344...523 {
            trialFail.sample(n, 5, frameMs: 8.2, fps: 60, thermal: .nominal)
            trialFail.presentation(n, delayMs: 0.1, skipped: false, fps: 60)
        }
        precondition(trialFail.ratio == 0.84)
        for n in 524...643 {
            trialFail.sample(n, 5, frameMs: 8.2, fps: 60, thermal: .nominal)
            trialFail.presentation(n, delayMs: 0.1, skipped: false, fps: 60)
        }
        precondition(trialFail.ratio == 0.92)

        var cooldownMask = DisplayBudget()
        for n in 1...3 { cooldownMask.sample(n, 16, frameMs: 19, fps: 60, thermal: .nominal) }
        precondition(cooldownMask.ratio == 0.92)
        for n in 4...171 {
            let gpu = n < 52 ? 12.0 : 6
            cooldownMask.sample(n, gpu, frameMs: gpu + 3.2, fps: 60, thermal: .nominal)
            cooldownMask.presentation(n, delayMs: 0.1, skipped: false, fps: 60)
        }
        precondition(cooldownMask.ratio == 1)
        for n in 172...375 {
            cooldownMask.sample(n, 9.5, frameMs: 13, fps: 60, thermal: .nominal)
            cooldownMask.presentation(n, delayMs: 0.1, skipped: n < 176, fps: 60)
        }
        precondition(cooldownMask.ratio == 1)

        var floorWindup = DisplayBudget()
        for n in 1...59 { floorWindup.sample(n, 22, frameMs: 25, fps: 60, thermal: .nominal) }
        precondition(floorWindup.ratio == 0.6)
        for n in 60...139 {
            floorWindup.sample(n, 12, frameMs: 15.5, fps: 60, thermal: .nominal)
            floorWindup.presentation(n, skipped: true, fps: 60)
        }
        precondition(floorWindup.ratio == 0.6)
        for n in 140...339 {
            floorWindup.sample(n, 5, frameMs: 8, fps: 60, thermal: .nominal)
            floorWindup.presentation(n, delayMs: 0.1, skipped: false, fps: 60)
        }
        precondition(floorWindup.ratio == 0.68)

        var stale = DisplayBudget()
        stale.configure(.auto, fps: 60, after: 0, at: 5, presented: 0)
        stale.sample(1, 12, frameMs: 15.5, began: 5, fps: 60, thermal: .nominal)
        for n in 1...10 { stale.presentation(n, skipped: true, began: 4.99, fps: 60) }
        precondition(stale.ratio == 1 && stale.delivered == 10)

        var fastSmooth = DisplayBudget()
        var fastLate = DisplayBudget()
        for n in 1...120 {
            fastSmooth.sample(n, 6, frameMs: 12, fps: 120, thermal: .nominal)
            fastSmooth.presentation(n, delayMs: 0.2, skipped: false, fps: 120)
        }
        for n in 1...3 {
            fastLate.sample(n, 6, frameMs: 12, fps: 120, thermal: .nominal)
            fastLate.presentation(n, delayMs: 8.4, skipped: false, fps: 120)
        }
        precondition(fastSmooth.ratio == 1 && fastLate.ratio == 0.92)
    }

    static func envelope(_ operation: String, _ data: String = "", id: Any = 1) -> LandscapeMessage? {
        LandscapeMessage(["action": "metal", "operation": operation, "generation": id, "payload": data])
    }

    static func entryTiming(_ plan: DisplayPlan) {
        let stopped = DisplayPlan(json: request(replay: 2, reduced: true))!
        for fps in [30, 60, 120] {
            let step = 1000 / Double(fps)
            for cut in [0.105, 0.22] {
                var clock = LandscapeClock()
                var reference = LandscapeClock()
                for n in 0...fps {
                    let now = Double(n) * step
                    let prior = clock.progress
                    clock.advance(plan, now: now, reset: false, pendingCut: cut)
                    reference.advance(plan, now: now, reset: false)
                    precondition(clock.delta == reference.delta && clock.clock == reference.clock)
                    precondition(clock.progress < cut)
                    if reference.progress < cut {
                        precondition(clock.progress == reference.progress)
                    } else {
                        precondition(clock.progress == prior)
                    }
                }
                let held = clock.elapsed
                let release = Double(fps + 1) * step
                clock.advance(plan, now: release, reset: false)
                precondition(clock.progress >= cut && abs(clock.elapsed - held - step) < 1e-6)
                for n in 1...(fps * 3) {
                    clock.advance(plan, now: release + Double(n) * step, reset: false)
                }
                precondition(clock.progress == 1)
                clock.advance(stopped, now: 5000, reset: true, pendingCut: cut)
                precondition(clock.clock == 0 && clock.progress == 0)
                clock.advance(stopped, now: 5000 + step, reset: false)
                precondition(clock.clock == 0 && clock.progress == 1)
                clock.advance(stopped, now: 5000 + 2 * step, reset: true, pendingCut: cut)
                precondition(clock.progress == 0)
                clock.advance(stopped, now: 5000 + 3 * step, reset: false)
                precondition(clock.progress == 1)
                clock.advance(plan, now: 6000, reset: true, pendingCut: 0)
                clock.advance(plan, now: 6000 + step, reset: false, pendingCut: 0)
                precondition(clock.progress == 0 && clock.elapsed == 0)
                clock.advance(plan, now: 6000 + 2 * step, reset: false)
                precondition(abs(clock.elapsed - step) < 1e-6)
            }
        }
        print("Display timing held the entry, kept the clock running and resumed without skipping ahead")
    }

    static func main() {
        let press = #"{"x":0.42,"y":0.51,"id":13,"pressedAt":185.312}"#
        precondition(envelope("press", press)?.point?.pressedAt == 185.312)
        precondition(envelope("point", press)?.point?.pressedAt == 185.312)
        precondition(envelope("press", #"{"x":0.42,"y":0.51,"id":13}"#) == nil)
        precondition(envelope("press", #"{"x":-0.42,"y":0.51,"id":13,"pressedAt":18}"#) == nil)
        let plan = envelope("plan", request())!.plan!
        entryTiming(plan)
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
        for (word, fillsTheGlass, isInFront) in [("false", false, false), ("true", true, false), ("alone", true, true)] {
            let cover = envelope("cover", word)?.cover
            precondition(cover?.fillsTheGlass == fillsTheGlass && cover?.isInFront == isInFront)
        }
        precondition(envelope("open")?.cover == nil)
        for bad in ["", "1", "TRUE", "true ", "null", "{}", "Alone", "behindPage"] {
            precondition(envelope("cover", bad) == nil)
        }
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
            limit.update(available: 2.2, intensity: 1, ceiling: nil, delta: 1000 / 120.0)
            precondition(abs(limit.value - (1 + 1.2 * Double(n) / 72)) < 1e-8)
        }
        limit.update(available: 1.31, intensity: 1, ceiling: nil, delta: 1)
        precondition(limit.value == 1.31 && !limit.changing)
        for _ in 0..<20 { limit.update(available: 12, intensity: 1, ceiling: nil, delta: 1000) }
        precondition(limit.value == 1600.0 / 203.0)
        limit.update(available: .nan, intensity: 1, ceiling: nil, delta: 0)
        precondition(limit.value == 1)
        highlightCeilings()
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
        for n in 4...170 { cooling.sample(n, n < 52 ? 5.6 : 4, fps: 120, thermal: .nominal) }
        for n in 171...204 { cooling.sample(n, 4.0, fps: 120, thermal: .serious) }
        for n in 205...323 { cooling.sample(n, 4.0, fps: 120, thermal: .fair) }
        precondition(cooling.ratio == 0.84)
        cooling.sample(324, 4.0, fps: 120, thermal: .fair)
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
        presentationCadence()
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
        print("Metal messages, atomic layout, HDR limits and ceilings, pacing and replay passed")
    }
}
