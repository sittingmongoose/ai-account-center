import Foundation

extension Checks {
    static func submissionBudget() {
        submissionTail()
        presentationDeadline()
        warmingStart()
        risingClock()
        savingClock()
        for fps in [30, 60, 90, 120] {
            let scale = 60.0 / Double(fps)
            func ratio(_ count: Int, window: Double, gpu: Double = 12, lead: Double = 4,
                       skips: Set<Int> = []) -> Double {
                var stats = MetalFlightSnapshot()
                var budget = DisplayBudget()
                budget.configure(.auto, fps: fps, after: 0, at: 1)
                for i in 0..<count {
                    let began = 1.0 + Double(i) / Double(fps)
                    let start = began + lead * scale / 1000
                    let target = began + 2.0 / Double(fps)
                    stats.recordSubmission()
                    stats.recordCompletion(start: start, end: start + gpu * scale / 1000, error: nil,
                                           began: began, deadline: start + window * scale / 1000)
                    stats.recordPresentation(skips.contains(i) ? 0 : target, target: target, began: began)
                }
                budget.sample(stats, fps: fps, thermal: .nominal)
                let result = budget.ratio
                budget.sample(stats, fps: fps, thermal: .nominal)
                precondition(budget.ratio == result && budget.measured == count && budget.delivered == count)
                return result
            }

            precondition(ratio(6, window: 11.9) == 1)
            precondition(ratio(7, window: 11.9) == 0.92)
            precondition(ratio(7, window: 13) == 1)
            precondition(ratio(9, window: 13, skips: [0]) == 1)
            precondition(ratio(8, window: 13, skips: [0, 1]) == 1)
            precondition(ratio(9, window: 13, skips: [0, 1]) == 0.92)
            precondition(ratio(9, window: 13, skips: [7, 8]) == 1)
            precondition(ratio(9, window: 15, skips: [0, 1]) == 1)
            precondition(ratio(9, window: 3, gpu: 9, lead: 13, skips: [0, 1]) == 1)
            precondition(ratio(9, window: 9, gpu: 9, lead: 7, skips: [0, 1]) == 0.92)
            precondition(ratio(3, window: 9, lead: 7) == 1)
            precondition(ratio(3, window: 9, gpu: 18, lead: 3) == 0.84)
            precondition(ratio(7, window: 32, gpu: 14.2, lead: 1) == 1)
            precondition(ratio(7, window: 32, gpu: 16.2, lead: 1) == 0.92)
            precondition(ratio(7, window: 17, gpu: 14.2, lead: 1) == 0.92)
            precondition(ratio(9, window: 32, skips: [0, 1, 2, 3]) == 1)
            precondition(ratio(3, window: 25, gpu: 26, lead: 3) == 0.76)
            for invalid in [0.0, -1, .nan, .infinity] {
                precondition(ratio(9, window: invalid, skips: [0, 1]) == 1)
            }

            var transient = DisplayBudget()
            for n in 1...2 {
                transient.sample(n, 12 * scale, fps: fps, thermal: .nominal)
                transient.presentation(n, skipped: true, fps: fps)
            }
            for n in 3...62 {
                transient.sample(n, 7.9 * scale, gpuWindowMs: 8.6 * scale, fps: fps, thermal: .nominal)
                transient.presentation(n, fps: fps)
            }
            for n in 63...91 {
                transient.sample(n, 12 * scale, gpuWindowMs: 13 * scale, fps: fps, thermal: .nominal)
            }
            precondition(transient.ratio == 1)

            for (window, expected) in [(11.5, 0.92), (15.0, 1.0)] {
                var budget = DisplayBudget()
                for n in 1...3 {
                    budget.sample(n, 16 * scale, frameMs: 19 * scale, fps: fps, thermal: .nominal)
                }
                precondition(budget.ratio == 0.92)
                for n in 4...147 {
                    budget.sample(n, 10 * scale, frameMs: 14 * scale, gpuWindowMs: window * scale,
                                  fps: fps, thermal: .nominal)
                }
                precondition(budget.ratio == expected)
                for n in 148...267 {
                    budget.sample(n, 6 * scale, frameMs: 10 * scale, gpuWindowMs: 15 * scale,
                                  fps: fps, thermal: .nominal)
                }
                precondition(budget.ratio == 1)
            }
        }
    }

    static func warmingStart() {
        let launch = [29.7, 38.5, 21.9, 12.4], steady = Array(repeating: 11.4, count: 600)
        for fps in [30, 60, 90, 120] {
            let scale = 60.0 / Double(fps)
            func lowest(_ worlds: [[Double]]) -> Double {
                var budget = DisplayBudget()
                var frame = 0, lowest = 1.0
                for world in worlds {
                    budget.configure(.auto, fps: fps, after: frame, at: 1 + Double(frame) / Double(fps),
                                     presented: frame, restarting: true)
                    for gpu in world {
                        let began = 1 + Double(frame) / Double(fps)
                        frame += 1
                        budget.sample(frame, gpu * scale, frameMs: (gpu + 3) * scale, gpuWindowMs: 27.6 * scale,
                                      began: began, fps: fps, thermal: .nominal)
                        budget.presentation(frame, delayMs: gpu > 20 ? 16.8 * scale : 0, began: began, fps: fps)
                        lowest = min(lowest, budget.ratio)
                    }
                }
                return lowest
            }
            precondition(lowest([launch + steady]) == 1)
            precondition(lowest([launch + steady, launch + steady]) == 1)
            precondition(lowest([launch + [23, 23] + steady]) == 1)
            precondition(lowest([launch + [23, 23, 23]]) == 0.76)
            precondition(lowest([launch + steady + [23, 23, 23]]) == 0.76)
        }
    }

    static func risingClock() {
        let crowded = [20.9, 24.4, 22.2, 22.2]
        let relieved = [14.5, 11.2, 10.7, 10.2, 9.5, 9.4, 9.4, 8.6, 8.5, 8.4, 8.1, 8.1, 8.2, 8, 7.8, 7.5, 7.4, 6.9,
                        7, 7.3, 7.3, 7.3, 7.2, 7.4, 7.8, 7.9, 8, 8.2, 7.8, 8.3, 8.6, 8.9, 9.3, 8.9, 9.5, 9.5, 9.9, 10.8]
        let entry = crowded.map { ($0, 1.0) } + relieved.map { ($0, 0.84) }
        for fps in [30, 60, 90, 120] {
            let scale = 60.0 / Double(fps)
            func play(_ count: Int, world: Int = .max, _ cost: (Int, Double) -> Double) -> (ratio: Double, changes: [Int]) {
                var budget = DisplayBudget()
                budget.configure(.auto, fps: fps, after: 0, at: 1)
                var changes = [Int]()
                for n in 0..<count {
                    let began = 1 + Double(n) / Double(fps), ratio = budget.ratio, gpu = cost(n, ratio)
                    budget.configure(.auto, fps: fps, after: n, at: began, presented: n, restarting: n % world == 0)
                    budget.sample(n + 1, gpu * scale, frameMs: (gpu + 3) * scale, gpuWindowMs: 27.6 * scale,
                                  began: began, fps: fps, thermal: .nominal)
                    budget.presentation(n + 1, delayMs: gpu > 24 ? 16.8 * scale : 0, began: began, fps: fps)
                    if budget.ratio != ratio { changes.append(n) }
                }
                return (budget.ratio, changes)
            }
            func paced(_ step: Int, _ ratio: Double) -> Double {
                guard entry.indices.contains(step) else { return 14 }
                let (gpu, drawn) = entry[step]
                return gpu * (ratio / drawn) * (ratio / drawn)
            }

            let once = play(900) { n, ratio in paced(n - 200, ratio) }
            precondition(once.ratio == 1 && once.changes.count == 2 && once.changes[1] - once.changes[0] < 30)
            let apart = play(2400) { n, ratio in paced(n % 600 - 200, ratio) }
            precondition(apart.ratio == 1 && apart.changes.count == 8)
            let visits = play(1920, world: 240) { n, ratio in paced(n % 240 - 62, ratio) }
            precondition(visits.ratio == 1 && visits.changes.count == 16)
            let leaving = play(480, world: 240) { n, ratio in paced(n - 235, ratio) }
            precondition(leaving.ratio == 1 && leaving.changes.count == 2)
            let crowding = play(480) { n, ratio in paced(n % 120 - 60, ratio) }
            precondition(crowding.ratio < 1 && crowding.changes.count <= 5)
            let heavy = play(900) { n, ratio in n < 200 ? 14 : 22 * ratio * ratio }
            precondition(heavy.ratio <= 0.84 && heavy.changes.count == 1)
        }
    }

    static func savingClock() {
        let busy = 0.66, work = { (ratio: Double) in 0.1 + 0.45 * ratio * ratio }
        for fps in [60, 120] {
            func play(seconds: Int, power: Double, load: (Int) -> Double = { _ in 1 }) -> (ratio: Double, late: Int, climbs: Int, falls: Int) {
                let refresh = 1000 / Double(fps)
                var budget = DisplayBudget()
                budget.configure(.auto, fps: fps, after: 0, at: 1)
                var clock = 1.0, late = 0, climbs = 0, falls = 0
                for n in 0..<seconds * fps {
                    let began = 1 + Double(n) / Double(fps), ratio = budget.ratio
                    let part = work(ratio) / clock * load(n), missed = part > 1
                    let wanted = min(power, work(ratio) / busy)
                    clock = missed ? power : clock + (wanted - clock) * (wanted > clock ? 0.12 : 0.03)
                    budget.sample(n + 1, part * refresh, frameMs: (part + 0.35) * refresh, began: began, fps: fps, thermal: .nominal)
                    budget.presentation(n + 1, delayMs: missed ? refresh : 0, began: began, fps: fps)
                    if missed { late += 1 }
                    if budget.ratio > ratio { climbs += 1 }
                    if budget.ratio < ratio { falls += 1 }
                }
                return (budget.ratio, late, climbs, falls)
            }

            let stumbled = play(seconds: 60, power: 1) { $0 < 60 ? 2.6 : 1 }
            precondition(stumbled.falls == 3 && stumbled.late == 5 && stumbled.climbs == 5 && stumbled.ratio == 1)
            let steady = play(seconds: 60, power: 1)
            precondition(steady.ratio == 1 && steady.late == 0 && steady.climbs == 0)
            for (power, ratio) in [(0.6, 0.92), (0.55, 0.84), (0.5, 0.76)] {
                let weak = play(seconds: 600, power: power)
                precondition(weak.ratio == ratio && weak.late == 0 && weak.climbs <= 12)
            }
        }
    }

    static func presentationDeadline() {
        for fps in [60, 120] {
            let refresh = 1 / Double(fps)
            func settle(horizon: Double = 3, _ work: (Double, Int) -> Double) -> (ratio: Double, lowest: Double, late: Int) {
                var stats = MetalFlightSnapshot()
                var budget = DisplayBudget()
                budget.configure(.auto, fps: fps, after: 0, at: 1)
                var lowest = 1.0, late = 0
                for n in 1...30 * fps {
                    let began = 1 + Double(n) * refresh
                    let start = began + 0.3 * refresh
                    let target = began + horizon * refresh
                    let finish = DisplayBudget.deadline(presenting: target, fps: fps)
                    let end = start + work(budget.ratio, n) * refresh
                    stats.recordSubmission()
                    stats.recordCompletion(start: start, end: end, error: nil, began: began, deadline: finish)
                    stats.recordPresentation(end > finish ? target + refresh : target, target: target, began: began)
                    if end > finish { late += 1 }
                    budget.sample(stats, fps: fps, thermal: .nominal)
                    lowest = min(lowest, budget.ratio)
                }
                return (budget.ratio, lowest, late)
            }

            let idling = settle { ratio, n in n % 20 < 8 ? 0.86 : 0.115 + 0.622 * ratio }
            precondition(idling.ratio == 1 && idling.lowest == 1 && idling.late == 0)
            let heavy = settle { ratio, _ in 0.1 + 1.1 * ratio * ratio }
            precondition(heavy.late == 0 && heavy.ratio < 0.9 && 0.1 + 1.1 * heavy.ratio * heavy.ratio <= 0.95)
            let warming = settle { ratio, n in (0.1 + 0.65 * ratio * ratio) * (1 + min(0.6, Double(n) / Double(20 * fps))) }
            precondition(warming.late == 0 && warming.ratio < 0.92 && 1.6 * (0.1 + 0.65 * warming.ratio * warming.ratio) <= 0.95)
            let short = settle(horizon: 2) { ratio, _ in 0.1 + 0.65 * ratio * ratio }
            precondition(short.ratio < 1 && 0.1 + 0.65 * short.ratio * short.ratio <= 0.7)
        }
    }

    static func submissionTail() {
        for fps in [30, 60, 90, 120] {
            let scale = 60.0 / Double(fps)
            func run(_ count: Int, restart: Int = 0, thermal: ProcessInfo.ThermalState = .nominal,
                     _ timing: (Int) -> (Double, Double)) -> (Double, Int) {
                var budget = DisplayBudget()
                budget.configure(.auto, fps: fps, after: 0, at: 1)
                var changes = 0
                for n in 1...count {
                    let began = 1 + Double(n) / Double(fps)
                    if n == restart {
                        budget.configure(.auto, fps: fps, after: n - 1, at: began, presented: n - 1, restarting: true)
                    }
                    let prior = budget.ratio
                    let (gpu, window) = timing(n)
                    budget.sample(n, gpu * scale, frameMs: (gpu + 3) * scale, gpuWindowMs: window * scale,
                                  began: began, fps: fps, thermal: thermal)
                    budget.sample(n, 18 * scale, gpuWindowMs: 9 * scale, began: began, fps: fps, thermal: thermal)
                    budget.presentation(n, began: began, fps: fps)
                    if budget.ratio != prior { changes += 1 }
                }
                return (budget.ratio, changes)
            }

            precondition(run(60) { ($0 % 20 == 19 ? 12.8 : 6, 13) } == (0.96, 1))
            precondition(run(60) { ($0 % 20 == 19 ? 11.8 : 6, 13) } == (1, 0))
            precondition(run(60) { ($0 == 14 || $0 == 42 ? 12.8 : 6, 13) } == (1, 0))
            precondition(run(60) { (8.2, $0 % 20 == 19 ? 8.5 : 13) } == (1, 0))
            precondition(run(660) { ($0 % 20 == 19 ? 12.8 : 6, 13) } == (0.96, 1))
            precondition(run(660) { ($0 % 20 == 19 ? ($0 <= 60 ? 12.8 : 12.6) : 6, 13) } == (0.96, 1))
            precondition(run(660) { ($0 % 20 == 19 ? ($0 <= 60 ? 13.6 : 12.8) : 6, 13) } == (0.92, 2))
            precondition(run(120) { ($0 % 20 == 19 ? 12.8 : 9.1, 13) } == (1, 0))
            precondition(run(121) { ($0 % 20 == 19 ? 12.8 : ($0 == 121 ? 6 : 9.1), 13) } == (0.96, 1))
            let busy: (Int) -> (Double, Double) = { ($0 % 20 == 0 ? 12.8 : 6, 13) }
            precondition(run(60, busy) == (1, 0))
            precondition(run(61, busy) == (0.96, 1))
            precondition(run(61, restart: 61, busy) == (1, 0))
            precondition(run(123, restart: 61, busy) == (1, 0))
            precondition(run(124, restart: 61, busy) == (0.96, 1))
            for (gpu, ratio) in [(8.5, 0.92), (9.5, 0.88), (10.5, 0.84)] {
                let result = run(147) { $0 <= 3 ? (18, 13) : (gpu, 12) }
                precondition(result == (ratio, ratio == 0.84 ? 1 : 2))
            }
            precondition(run(147) { $0 <= 3 ? (18, 13) : (9.5, $0 % 30 == 0 ? 9 : 12) } == (0.88, 2))
            precondition(run(600, thermal: .serious) { _ in (4, 13) } == (0.84, 1))
            precondition(run(600, thermal: .critical) { _ in (4, 13) } == (0.68, 1))
        }
        for period in [13, 24, 41] {
            var budget = DisplayBudget()
            var changes = 0
            for n in 1...7200 {
                let before = budget.ratio
                let phase = Double((n - 1) % period) / Double(period - 1)
                let gpu = (6 + 6.5 * before * before) * (0.5 + 0.5 * phase * phase)
                let window = 13 + 0.4 * sin(Double(n) * Double(2).squareRoot())
                budget.sample(n, gpu, frameMs: gpu + 3, gpuWindowMs: window, fps: 60, thermal: .nominal)
                budget.presentation(n, skipped: gpu > window, fps: 60)
                if budget.ratio != before { changes += 1 }
            }
            precondition(changes <= 4 && budget.ratio >= 0.92)
        }
    }
}
