import Foundation

@MainActor
private final class Capture {
    var metrics: MetalFlightMetrics { pace.metrics }
    let pace: MacPace
    private(set) var finishes = 0

    convenience init(limit: Int = 5) {
        self.init(pace: MacPace(limit: limit))
    }

    init(pace: MacPace) {
        self.pace = pace
        pace.run = 1
        pace.name = "first"
    }

    func time(_ n: Int) -> Double { 10 + Double(n) / 60 }

    func update(_ n: Int) -> Int? {
        let t = time(n)
        return pace.update(version: 1, hz: 60, latency: 1, requested: t, afterInput: t,
                           deadline: t + 0.01, target: t + 1.0 / 60, activating: false)
    }

    func dispatch(_ n: Int) {
        let id = update(n)
        precondition(id == n)
        pace.dispatch(id, at: time(n))
    }

    func receive(_ n: Int, _ snapshot: MetalFlightSnapshot) {
        let t = time(n)
        pace.receive(n, .init(frame: n + 1, ratio: 1, dispatchMs: 0, cpuMs: 2, committed: t + 0.001,
                              submittedSlackMs: 8, returned: t + 0.002, inFlight: snapshot.inFlight - 1,
                              gpuThrough: snapshot.gpuSamples, deliveryThrough: snapshot.presentationSamples,
                              poseAgeMs: nil, eyeMs: nil, phases: nil), snapshot)
    }

    func report(_ n: Int) {
        pace.reported(n, at: time(n) + 0.003)
    }

    func submit(_ n: Int) {
        dispatch(n)
        metrics.submit()
        receive(n, metrics.snapshot())
        report(n)
    }

    func complete(_ n: Int, error: String? = nil, offscreen: Bool = false) {
        let t = time(n)
        metrics.complete(n % MetalFlights.capacity, start: t + 0.002, end: t + 0.009, error: error,
                         began: t, deadline: t + 0.01, offscreen: offscreen)
    }

    func present(_ n: Int, at stamp: Double? = nil) {
        metrics.present(stamp ?? (time(n) + 1.0 / 60), id: n + 1, began: time(n))
    }

    func drain(waiting: Bool, deadline: DispatchTime = .now() + .seconds(1), events: () -> Void = {}) async {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            pace.drain(until: deadline) { [self] in
                finishes += 1
                precondition(finishes == 1)
                continuation.resume()
            }
            precondition(finishes == (waiting ? 0 : 1))
            events()
        }
        precondition(finishes == 1)
    }

    func write(_ output: URL, success: Bool, timedOut: Bool = false) throws -> [[String: Any]] {
        let ok = try pace.write(to: output)
        precondition(ok == success)
        let lines = try String(contentsOf: output, encoding: .utf8).split(separator: "\n")
        let rows = try lines.map { try JSONSerialization.jsonObject(with: Data($0.utf8)) as! [String: Any] }
        let footer = rows.last!
        precondition(footer["complete"] as? Bool == success && footer["timedOut"] as? Bool == timedOut)
        precondition((footer["drainEnd"] as! Double) >= (footer["captureEnd"] as! Double))
        return rows
    }
}

@main
struct PaceCheck {
    @MainActor
    static func main() async throws {
        let output = URL(fileURLWithPath: CommandLine.arguments[1])
        let scratch = output.appendingPathExtension(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: scratch) }

        let trace = Capture()
        trace.submit(0)
        trace.submit(1)
        for n in [1, 0] { trace.complete(n) }
        trace.present(0)
        trace.present(1, at: 0)
        trace.submit(2)
        trace.present(2)
        trace.complete(2)
        trace.pace.refuse(trace.update(3), .scene)
        trace.submit(4)
        await trace.drain(waiting: true) {
            trace.present(4)
            trace.complete(4)
        }
        let rows = try trace.write(output, success: true)
        precondition(rows.count == 14 && rows[3]["state"] as? String == "scene")
        precondition(rows[5]["began"] as? Double == trace.time(1) && rows[10]["presented"] as? Double == 0)
        precondition(rows[8]["began"] as? Double == trace.time(4) && rows[12]["began"] as? Double == trace.time(4))
        precondition(rows[13]["dropped"] as? Int == 0 && rows[13]["ticks"] as? Int == 5)
        precondition(rows[13]["gpuAtEnd"] as? Int == 3 && rows[13]["deliveriesAtEnd"] as? Int == 3)
        precondition(trace.update(5) == nil)
        _ = try trace.write(scratch, success: false)

        let ready = Capture()
        ready.submit(0)
        ready.complete(0)
        ready.present(0)
        await ready.drain(waiting: false)
        _ = try ready.write(scratch, success: true)

        let empty = Capture()
        await empty.drain(waiting: false)
        let noDisplay = try empty.write(scratch, success: true)
        precondition(noDisplay.count == 1 && noDisplay[0]["submitted"] as? Int == 0)

        let wrap = Capture(limit: 64)
        for n in 0..<64 {
            wrap.submit(n)
            wrap.complete(n)
            wrap.present(n)
        }
        await wrap.drain(waiting: false)
        let rotated = try wrap.write(scratch, success: true)
        precondition(rotated.count == 193 && rotated.last!["dropped"] as? Int == 0)

        let encoding = Capture()
        encoding.dispatch(0)
        await encoding.drain(waiting: true) {
            encoding.metrics.submit()
            let stale = encoding.metrics.snapshot()
            encoding.complete(0)
            encoding.present(0)
            encoding.receive(0, stale)
            precondition(encoding.finishes == 0)
            encoding.report(0)
        }
        let encoded = try encoding.write(scratch, success: true)
        precondition(encoded.last!["submittedAtEnd"] as? Int == 0 && encoded.last!["submitted"] as? Int == 1)

        let tail = Capture()
        for n in 0..<3 { tail.submit(n); tail.complete(n) }
        await tail.drain(waiting: true) {
            tail.present(2)
            tail.present(0)
            tail.present(1, at: 0)
        }
        let delivered = try tail.write(scratch, success: true)
        precondition(delivered.last!["deliveriesAtEnd"] as? Int == 0 && delivered.last!["deliveries"] as? Int == 3)

        let spare = Capture()
        spare.submit(0)
        spare.present(0)
        spare.complete(0)
        spare.metrics.submit()
        await spare.drain(waiting: true) { spare.complete(1, offscreen: true) }
        let extra = try spare.write(scratch, success: true)
        precondition(extra[2]["offscreen"] as? Bool == true && extra.last!["deliveries"] as? Int == 1)

        let missingDelivery = Capture()
        missingDelivery.submit(0)
        missingDelivery.complete(0)
        await missingDelivery.drain(waiting: true, deadline: .now())
        missingDelivery.present(0)
        let lost = try missingDelivery.write(scratch, success: false, timedOut: true)
        precondition(lost.last!["deliveries"] as? Int == 0 && lost.last!["gpu"] as? Int == 1)

        let missingFeedback = Capture()
        missingFeedback.submit(0)
        missingFeedback.present(0)
        await missingFeedback.drain(waiting: true, deadline: .now())
        let unknown = try missingFeedback.write(scratch, success: false, timedOut: true)
        precondition(unknown.last!["gpu"] as? Int == 0 && unknown.last!["deliveries"] as? Int == 1)

        let missingReport = Capture()
        missingReport.dispatch(0)
        missingReport.metrics.submit()
        missingReport.receive(0, missingReport.metrics.snapshot())
        missingReport.complete(0)
        missingReport.present(0)
        await missingReport.drain(waiting: true, deadline: .now())
        let pending = try missingReport.write(scratch, success: false, timedOut: true)
        precondition(pending.last!["pendingReports"] as? Int == 1)

        let failed = Capture()
        failed.submit(0)
        failed.present(0)
        await failed.drain(waiting: true) { failed.complete(0, error: "failed") }
        let fault = try failed.write(scratch, success: false)
        precondition(fault.last!["faults"] as? Int == 1)

        let missingTiming = Capture()
        missingTiming.submit(0)
        missingTiming.metrics.complete(0, start: 0, end: 0, error: nil, began: missingTiming.time(0),
                                       deadline: 0, offscreen: false)
        missingTiming.present(0)
        await missingTiming.drain(waiting: false)
        let noTiming = try missingTiming.write(scratch, success: false)
        precondition(noTiming.last!["completed"] as? Int == 1 && noTiming.last!["gpu"] as? Int == 0)

        let invalid = Capture()
        invalid.submit(0)
        invalid.complete(0)
        invalid.present(0, at: .nan)
        await invalid.drain(waiting: false)
        let invalidRows = try invalid.write(scratch, success: false)
        precondition(invalidRows.last!["invalidPresentations"] as? Int == 1)

        let duplicate = Capture()
        for n in 0..<2 { duplicate.submit(n); duplicate.complete(n); duplicate.present(0) }
        await duplicate.drain(waiting: false)
        _ = try duplicate.write(scratch, success: false)
        precondition(MacPace(visits: 0, seconds: 10, readiness: 20, peak: 60) == nil)
        precondition(MacPace(visits: 1, seconds: .infinity, readiness: 20, peak: 60) == nil)
        precondition(MacPace(visits: Int.max, seconds: 10, readiness: 20, peak: 60) == nil)
        precondition(MacPace(visits: 1, seconds: 10, readiness: -.infinity, peak: 60) == nil)
        precondition(MacPace(visits: 1, seconds: 10, readiness: 20, peak: 0) == nil)
        let fractional = Capture(pace: MacPace(visits: 2, seconds: 1.001, readiness: 1, peak: 120)!)
        for n in 0..<482 {
            precondition(fractional.update(n) == n)
            fractional.pace.refuse(n, .scene)
        }
        precondition(fractional.update(482) == nil)
        await fractional.drain(waiting: false)
        _ = try fractional.write(scratch, success: false)
        let long = Capture(pace: MacPace(visits: 128, seconds: 10, readiness: 20, peak: 60)!)
        for n in 0..<(128 * 10 * 60) {
            long.submit(n)
            long.complete(n)
            long.present(n)
        }
        await long.drain(waiting: false)
        let complete = try long.pace.write(to: scratch)
        precondition(complete)
        print("PASS long tour across timing pages, finite limits, overflow and fractional durations")
        print("PASS Mac pacing, final reports, callback ordering, offscreen work, loss, faults and overflow")
    }
}
