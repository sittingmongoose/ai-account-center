import Foundation
import IOKit.pwr_mgt
import QuartzCore

extension DemoController {
    func start() {
        IOPMAssertionCreateWithName(kIOPMAssertionTypeNoDisplaySleep as CFString, IOPMAssertionLevel(kIOPMAssertionLevelOn),
                                    "AAC Landscapes benchmark" as CFString, &idleAssertion)
        benchmarkStart = CACurrentMediaTime()
        #if !MAC_TAKE_LAB
        let leanClock = config["LANDSCAPE_LEAN_CLOCK"]
        let origin: SIMD3<Float> = usesPanel ? SIMD3(0, 0, 550) : EyePose.reference
        let path = LeanPath(config, origin: origin)
        if leanClock == "reference" && path == nil {
            fail("Reference motion needs a finite lab path")
            return
        }
        if let path {
            simulated = true
            surface.recenter()
            let start = benchmarkStart
            if leanClock == "camera" {
                cameraSeat = { capture in path.offset(Float(capture - start)) }
            } else if leanClock == "reference" {
                referenceClock = ReferenceLeanClock(start: start)
            }
            log(["synthetic": path.seat, "withHands": config["LANDSCAPE_VISION"] == "1"])
        }
        surface.onFrame = { [weak self] now in self?.benchmarkFrame(now, path: path) }
        #endif
        startLeg()
    }

    private func startLeg() {
        guard benchmarkIndex < suite.count else { finish(0); return }
        let arms = (config["LANDSCAPE_ARMS"] ?? "").split(separator: ",").map(String.init)
        if !arms.isEmpty {
            let arm = arms[benchmarkIndex % arms.count]
            studyArm = arm
            let leads = (config["LANDSCAPE_LEADS"] ?? "").split(separator: ",")
            surface.measuredLatency(leads.indices.contains(benchmarkIndex) ? Float(leads[benchmarkIndex]) ?? 1 : 1)
            handsOn = arm == "both"
            #if !MAC_TAKE_LAB
            if (arm == "off") == tracking { toggleTracking() }
            if tracking { tracker.configureHands(handsOn) }
            #endif
        }
        guard let next = sequence.firstIndex(of: suite[benchmarkIndex]) else { fail("Unknown landscape"); return }
        legStart = nil
        refreshed = false
        select(next)
        benchmarkDeadline = Timer.scheduledTimer(withTimeInterval: Self.presentationTimeout, repeats: false) { [weak self] _ in
            #if MAC_TAKE_LAB
            MainActor.assumeIsolated { self?.fail("Native 60 Hz presentation and full audio did not become ready") }
            #else
            MainActor.assumeIsolated { self?.fail("Presentation timeout") }
            #endif
        }
    }

    func benchmarkPresented() {
        guard legStart == nil else { return }
        legStart = CACurrentMediaTime()
        #if !MAC_TAKE_LAB
        benchmarkDeadline?.invalidate()
        benchmarkDeadline = Timer.scheduledTimer(withTimeInterval: runLength, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                guard self.fpsCount > 0 else { self.fail("No frame metrics"); return }
                self.log(["complete": self.suite[self.benchmarkIndex], "presentations": self.presentCount, "samples": self.fpsCount])
                self.benchmarkIndex += 1
                self.startLeg()
            }
        }
        #endif
    }

    private func benchmarkFrame(_ now: Double, path: LeanPath?) {
        if let path, cameraSeat == nil {
            if referenceClock == nil {
                surface.pose(path.offset(Float(now - benchmarkStart) - 0.072), capture: now - 0.072, arrival: now)
            } else if let capture = referenceClock?.capture(at: now) {
                surface.pose(path.offset(Float(capture - benchmarkStart)), capture: capture, arrival: now)
            }
        }
        guard let legStart, !refreshed else { return }
        let portion = (now - legStart) / runLength
        let overlap = config["LANDSCAPE_OVERLAP"]
        if portion >= (overlap == "entrance" ? 0 : 0.64) {
            turn = 0
            control()
            refreshed = true
            if runLength >= 6 && config["LANDSCAPE_STILL"] != "1" {
                pending = updates[activation % updates.count][drawing]
                prepared += 1
                refreshAt = now
                log(["prepare": prepared])
                if overlap == "replay" { restartScene() }
                send("prepare", pending)
            }
        } else if config["LANDSCAPE_STILL"] != "1" && portion > 0.33 {
            let phase = (portion - 0.33) / 0.31 * 2 * .pi
            turn = config["LANDSCAPE_CIRCLE"] == "1" ? phase : sin(phase) * 0.65
            control()
        }
    }
}
