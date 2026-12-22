import Foundation
import QuartzCore

@MainActor
final class MacTakeRun {
    typealias Message = DemoController.Message
    let policy = MacTakePolicy(ProcessInfo.processInfo.environment)
    private(set) var load = MacTakeLoad()
    private(set) var measurement: Message?
    private var handTimes = [Double]()
    private var poseAges = [Double]()
    private var initialAudio: UInt64?
    private var lastAudio: UInt64 = 0
    var started: Bool { initialAudio != nil }

    static func configure(_ config: [String: String]) -> Bool {
        guard let policy = MacTakePolicy(config), config["AAC_MAC_TAKE"] != nil,
              let scene = config["LANDSCAPE_LIST"], MacScene.order.contains(scene),
              let expected = Int(config["LANDSCAPE_SECONDS"] ?? ""), expected >= 3,
              config["LANDSCAPE_CAPACITY"] == nil, config["LANDSCAPE_CHECK_SONGS"] == nil,
              config["LANDSCAPE_LEAN"] == nil, config["LANDSCAPE_VISION"] == nil else { return false }
        let required = [
            "LANDSCAPE_LAYOUT": "window", "LANDSCAPE_POLICY": policy.rawValue, "LANDSCAPE_ARMS": "both",
            "LANDSCAPE_SENSOR": "30", "LANDSCAPE_MIX": "1", "LANDSCAPE_AUDIO": "native",
            "LANDSCAPE_AUDIO_MIX": "full", "LANDSCAPE_PACE": "1"
        ]
        for (key, value) in required {
            if let requested = config[key], requested != value { return false }
            guard setenv(key, value, 1) == 0 else { return false }
        }
        return true
    }

    func absorb(_ owner: DemoController) {
        load.delivered += owner.cameraFrames
        load.poses += owner.poseCount
        handTimes.append(contentsOf: owner.handDelays)
        poseAges.append(contentsOf: owner.poseAges)
        load.inferences = handTimes.count
        load.errors += owner.shapes["error"] ?? 0
        load.hands += owner.recognitionCount
        load.gestures += owner.gestureCount
    }

    private func audioCounter(_ metrics: Message?) -> UInt64? {
        guard let metrics, metrics["backend"] as? String == "native",
              metrics["preset"] as? String == "full", metrics["nativeActivations"] as? Int == 1,
              let native = metrics["native"] as? Message, native["running"] as? Bool == true,
              let blocks = native["blocks"] as? UInt64, let idle = native["idleBlocks"] as? UInt64,
              blocks > idle, let starts = native["starts"] as? UInt64, starts > 0 else { return nil }
        return native["sourceFrames"] as? UInt64
    }

    func sample(_ owner: DemoController, info: Message) {
        guard let policy, policy.accepts(info, resolved: owner.resolution.rawValue),
              let counter = audioCounter(info["h34"] as? Message),
              owner.soundReady, owner.soundOn, owner.soundWorld, owner.allowHands,
              !owner.reduceMotion else {
            if started { owner.fail("Lost native audio, gestures or requested rendering policy") }
            return
        }
        let frames = info["frames"] as? Int ?? 0
        let audioFrames = info["audioFrames"] as? Int ?? 0
        if started {
            guard counter > lastAudio, owner.tracking else { owner.fail("Take workload stopped"); return }
            lastAudio = counter
            load.samples += 1
            load.frames += frames
            load.litFrames += info["litFrames"] as? Int ?? 0
            load.audioFrames += audioFrames
            return
        }
        guard owner.legStart != nil, frames > 0, audioFrames > 0 else { return }
        initialAudio = counter
        lastAudio = counter
        owner.benchmarkDeadline?.invalidate()
        owner.benchmarkDeadline = Timer.scheduledTimer(withTimeInterval: owner.runLength + 5, repeats: false) { [weak owner] _ in
            MainActor.assumeIsolated { owner?.fail("Incomplete local take") }
        }
        owner.tracker.takeFinished = { [weak owner] report in
            Task { @MainActor in
                guard let owner else { return }
                await owner.tracker.drainHands()
                owner.take.complete(owner, report: report)
            }
        }
        owner.log(["takeStart": true, "expectedSeconds": owner.runLength, "takePolicy": policy.rawValue])
        owner.toggleTracking()
    }

    private func complete(_ owner: DemoController, report: MacTakeReport) {
        absorb(owner)
        let clock = report.clock
        let faceTimes = report.detections.times.sorted()
        load.faces = report.detections.found
        load.faceErrors = report.detections.errors
        let finalAudio = audioCounter(owner.studioAudio.metrics())
        var data: Message = [
            "measurementOnly": true, "duration": clock.duration, "elapsed": report.elapsed,
            "sourceStart": clock.origin, "nominalHz": report.nominalHz, "size": report.size,
            "fieldOfView": MacFace.assumedFieldOfView, "calibratedField": false,
            "sourceCadence": report.sourceCadence, "pacedCadence": report.pacedCadence,
            "decoded": clock.decoded, "paced": clock.paced, "skipped": clock.skipped,
            "delivered": load.delivered, "poses": load.poses, "inferences": load.inferences,
            "handErrors": load.errors, "hands": load.hands, "gestures": load.gestures,
            "faceRequests": faceTimes.count, "facesFound": load.faces,
            "faceErrors": load.faceErrors,
            "motionFrames": report.motionFrames, "sampledFrames": load.frames, "litFrames": load.litFrames,
            "audioFrames": load.audioFrames
        ]
        handTimes.sort()
        poseAges.sort()
        if !handTimes.isEmpty { data["hand95Ms"] = handTimes[handTimes.count * 95 / 100] }
        if !poseAges.isEmpty { data["poseAge95Ms"] = poseAges[poseAges.count * 95 / 100] }
        if !faceTimes.isEmpty { data["face95Ms"] = faceTimes[faceTimes.count * 95 / 100] }
        if let finalAudio, let initialAudio, finalAudio >= initialAudio {
            data["nativeAudioFrames"] = finalAudio - initialAudio
        }
        if !report.processing.isEmpty {
            data["processingMedian"] = report.processing[report.processing.count / 2]
            data["processing95"] = report.processing[report.processing.count * 95 / 100]
            data["late95Ms"] = report.lateness[report.lateness.count * 95 / 100]
        }
        if !report.decode.isEmpty { data["decode95Ms"] = report.decode[report.decode.count * 95 / 100] }
        guard MacTakeMeasured(clock, load), owner.tracking, owner.allowHands, owner.soundOn,
              owner.soundWorld, owner.soundReady, let policy, owner.resolution.rawValue == policy.rawValue,
              !owner.reduceMotion,
              let finalAudio, finalAudio >= lastAudio else {
            owner.log(["incompleteTake": data])
            owner.fail("Incomplete face, hands, audio or presentation evidence")
            return
        }
        data["takePolicy"] = policy.rawValue
        measurement = data
        owner.finish(0)
    }
}
