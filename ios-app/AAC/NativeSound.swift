#if DUO_AUDIO_TRIAL
import AVFoundation
import CryptoKit
import Foundation
import JavaScriptCore
import QuartzCore
import UIKit

private enum DuoAudioError: Error {
    case program, sample, format, output
}

private struct DuoReel: Decodable, Sendable {
    let url: String
    let frames: Int
    let channels: Int
    let bytes: Int
    let padding: Int
    let clips: [[Int]]
}

private final class DuoSamples: @unchecked Sendable {
    let pcm: AVAudioPCMBuffer
    let delay: Int
    let verificationMS: Double
    let decodeMS: Double
    var bytes: Int { Int(pcm.frameCapacity) * Int(pcm.format.channelCount) * 4 }

    init(_ reel: DuoReel) throws {
        let start = CACurrentMediaTime()
        let parts = reel.url.split(separator: "/")
        guard parts.count == 3, parts[0] == "pkg", parts[1].count == 12, parts[2].hasSuffix(".mp3"),
              let file = Bundle.main.url(forResource: String(parts[2].dropLast(4)), withExtension: "mp3"),
              let data = try? Data(contentsOf: file, options: .mappedIfSafe), data.count == reel.bytes,
              SHA256.hash(data: data).prefix(6).map({ String(format: "%02x", $0) }).joined() == String(parts[1])
        else { throw DuoAudioError.sample }
        let verified = CACurrentMediaTime()
        let input = try AVAudioFile(forReading: file, commonFormat: .pcmFormatFloat32, interleaved: false)
        let format = input.processingFormat
        guard format.sampleRate == 44100, !format.isInterleaved, Int(format.channelCount) == reel.channels,
              (1...2).contains(reel.channels), (1...6500000).contains(reel.frames),
              input.length > 0, input.length <= AVAudioFramePosition(reel.frames + 4096),
              let pcm = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(reel.frames + 4096))
        else { throw DuoAudioError.format }
        try Task.checkCancellation()
        try input.read(into: pcm)
        let length = Int32(pcm.frameLength)
        let delay = DuoDelay(length, Int32(reel.frames))
        guard delay >= 0, let samples = pcm.floatChannelData else { throw DuoAudioError.format }
        for clip in reel.clips {
            guard clip.count == 3, clip[0] >= 0, clip[1] > 0,
                  clip[0] + clip[1] + Int(delay) <= Int(length) else { throw DuoAudioError.format }
            if clip[2] == 1 {
                for side in 0..<reel.channels {
                    guard DuoSeam(samples[side], length, Int32(clip[0]) + delay, Int32(clip[1]), Int32(reel.padding))
                    else { throw DuoAudioError.format }
                }
            }
        }
        self.pcm = pcm
        self.delay = Int(delay)
        verificationMS = (verified - start) * 1000
        decodeMS = (CACurrentMediaTime() - verified) * 1000
    }
}

private actor DuoDecoder {
    static let shared = DuoDecoder()

    func read(_ reel: DuoReel) throws -> DuoSamples {
        try Task.checkCancellation()
        return try autoreleasepool { try DuoSamples(reel) }
    }
}

private final class DuoOutput: @unchecked Sendable {
    let mixer: OpaquePointer
    @MainActor private(set) var buffers = [Int: DuoSamples]()

    init() throws {
        guard let address = DuoCreate() else { throw DuoAudioError.output }
        mixer = address
    }

    deinit { DuoDestroy(mixer) }

    @MainActor
    func bind(_ samples: DuoSamples, id: Int) throws {
        let delay = samples.delay
        guard let data = samples.pcm.floatChannelData,
              DuoBind(mixer, Int32(id), data[0] + delay,
                      samples.pcm.format.channelCount == 2 ? data[1] + delay : nil,
                      Int32(samples.pcm.frameLength) - Int32(delay)) else { throw DuoAudioError.sample }
        buffers[id] = samples
    }

    @MainActor
    func evict(_ id: Int) -> Bool {
        guard DuoRelease(mixer, Int32(id)) else { return false }
        buffers.removeValue(forKey: id)
        return true
    }

    func node(format: AVAudioFormat) -> AVAudioSourceNode {
        AVAudioSourceNode(format: format) { [self] silent, stamp, count, list in
            let output = UnsafeMutableAudioBufferListPointer(list)
            guard output.count == 2, output[0].mDataByteSize >= count * 4, output[1].mDataByteSize >= count * 4,
                  let left = output[0].mData, let right = output[1].mData else { return -50 }
            let time = stamp.pointee
            let idle = DuoRender(mixer, left.assumingMemoryBound(to: Float.self), right.assumingMemoryBound(to: Float.self),
                                 count, time.mFlags.contains(.sampleTimeValid) ? time.mSampleTime : -1,
                                 time.mFlags.contains(.hostTimeValid) ? time.mHostTime : 0)
            silent.pointee = idle ? true : false
            return 0
        }
    }
}

@MainActor
final class NativeSound {
    typealias Message = [String: Any]
    private let session = AVAudioSession.sharedInstance()
    private var engine = AVAudioEngine()
    private let output: DuoOutput
    private let js: JSContext
    private let plan: JSValue
    private let reels: [DuoReel]
    private let report: (Message) -> Void
    private let failure: (String, String?) -> Void
    private var observers: [NSObjectProtocol] = []
    private var load: Task<Void, Never>?
    private var reading: Int?
    private var requested = 0
    private var available = 0
    private var recent: [Int] = []
    private var active = false
    private var suspended = false
    private var generation = 0
    private let reuse = ProcessInfo.processInfo.environment["LANDSCAPE_REUSE"] == "1"
    private let pcmReuse = LandscapeK5.launch.enabled("PCMREUSE")
    private let memoryTrial = Int(ProcessInfo.processInfo.environment["LANDSCAPE_RELEASE_AT"] ?? "")
    private var conserveMemory = false
    private var cacheHits = 0
    private var reads = 0
    private var peakBytes = 0
    private var frames = 0
    private var sends = 0
    private var commands = 0
    private var bridgeMS = 0.0
    private var longestMS = 0.0
    private var lastPresentation = 0.0
    private var lastClock = 0.0
    private var priorCategory: AVAudioSession.Category?
    private var priorMode: AVAudioSession.Mode = .default
    private var priorOptions: AVAudioSession.CategoryOptions = []
    private var priorPeriod = 0.0
    private var priorRate = 0.0
    private var requestedRate = 0.0
    private var requestedPeriod = 0.0

    init(report: @escaping (Message) -> Void, failure: @escaping (String, String?) -> Void) throws {
        self.report = report
        self.failure = failure
        output = try DuoOutput()
        guard let context = JSContext(),
              let bundle = Bundle.main.url(forResource: "DuoSound", withExtension: "jsbundle") else { throw DuoAudioError.program }
        context.evaluateScript(try String(contentsOf: bundle, encoding: .utf8), withSourceURL: bundle)
        guard context.exception == nil, let plan = context.objectForKeyedSubscript("duoSound"), plan.isObject,
              let source = plan.forProperty("manifest")?.toString() else { throw DuoAudioError.program }
        js = context
        self.plan = plan
        reels = try JSONDecoder().decode([DuoReel].self, from: Data(source.utf8))
        guard reels.count == 17, reels[0].clips.count == 72, reels[1...8].reduce(0, { $0 + $1.clips.count }) == 57,
              reels[9...16].allSatisfy({ $0.channels == 2 && $0.clips.count == 1 }) else { throw DuoAudioError.program }
    }

    func start(config: [String: String], suspended: Bool) throws {
        guard !active else { throw DuoAudioError.output }
        self.suspended = suspended
        priorCategory = session.category
        priorMode = session.mode
        priorOptions = session.categoryOptions
        priorPeriod = session.preferredIOBufferDuration
        priorRate = session.preferredSampleRate
        try session.setCategory(.ambient, mode: .default, options: [])
        if let rate = Double(config["LANDSCAPE_AUDIO_RATE"] ?? ""), [44100.0, 48000.0].contains(rate) {
            requestedRate = rate
            try session.setPreferredSampleRate(rate)
        }
        let ms = Double(config["LANDSCAPE_AUDIO_BUFFER_MS"] ?? "") ?? 10.667
        if (2...50).contains(ms) {
            requestedPeriod = ms / 1000
            try session.setPreferredIOBufferDuration(requestedPeriod)
        }
        try activate()
    }

    private func activate() throws {
        guard let format = AVAudioFormat(standardFormatWithSampleRate: 44100, channels: 2) else {
            throw DuoAudioError.format
        }
        try session.setActive(true)
        active = true
        let device = engine.outputNode.outputFormat(forBus: 0)
        guard device.sampleRate > 0, device.channelCount > 0 else { throw DuoAudioError.output }
        let source = output.node(format: format)
        engine.attach(source)
        try engine.connectNode(source, to: engine.mainMixerNode, format: format)
        engine.prepare()
        try engine.start()
        if suspended { engine.pause() }
        let observing = generation
        observers.append(NotificationCenter.default.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: nil) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.active, self.generation == observing else { return }
                self.releaseIdleAudio()
            }
        })
        observe(AVAudioSession.didBecomeInactiveNotification, "interruption", session)
        observe(AVAudioSession.routeChangeNotification, "route")
        observe(AVAudioSession.mediaServicesWereLostNotification, "lost")
        observe(AVAudioSession.mediaServicesWereResetNotification, "reset")
        observe(.AVAudioEngineConfigurationChange, "configuration", engine)
        report(["started": route(), "generation": generation, "suspended": suspended])
    }

    private func silence() {
        generation += 1
        for token in observers { NotificationCenter.default.removeObserver(token) }
        observers.removeAll()
        engine.stop()
    }

    func reopen() throws {
        guard active else { throw DuoAudioError.output }
        silence()
        try session.setActive(false)
        active = false
        engine = AVAudioEngine()
        try activate()
    }

    private func observe(_ name: Notification.Name, _ reason: String, _ object: AnyObject? = nil) {
        let observing = generation
        let token = NotificationCenter.default.addObserver(forName: name, object: object, queue: nil) { [weak self] note in
            let routeCode = (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? NSNumber)?.uintValue
            let source = name == AVAudioSession.didBecomeInactiveNotification
                ? (note.userInfo?[AVAudioSession.deactivationContextKey] as? AVAudioSession.DeactivationContext)?.source
                : nil
            Task { @MainActor [weak self] in
                guard let self, self.active, observing == self.generation else { return }
                var record: Message = ["notification": source == .app ? "appDeactivation" : reason,
                                       "routeReason": routeCode ?? 0, "generation": observing]
                if let source { record["deactivationSource"] = source.rawValue }
                if reason != "reset" && reason != "lost" { record["route"] = self.route() }
                self.report(record)
                if source == .app { return }
                if reason == "route" && routeCode != AVAudioSession.RouteChangeReason.oldDeviceUnavailable.rawValue &&
                    (self.suspended || self.engine.isRunning) { return }
                self.failure(reason, nil)
            }
        }
        observers.append(token)
    }

    private func route() -> Message {
        let outputFormat = engine.outputNode.outputFormat(forBus: 0)
        let mixerRate = engine.mainMixerNode.outputFormat(forBus: 0).sampleRate
        return ["outputs": session.currentRoute.outputs.map { $0.portType.rawValue },
                "category": session.category.rawValue, "rate": session.sampleRate, "period": session.ioBufferDuration,
                "bufferFrames": (session.sampleRate * session.ioBufferDuration).rounded(),
                "outputLatency": session.outputLatency, "presentationLatency": engine.outputNode.presentationLatency,
                "sourceRate": 44100, "mixerRate": mixerRate, "sourceRateMismatch": mixerRate != 44100,
                "outputRateMismatch": outputFormat.sampleRate != mixerRate,
                "hardwareRate": outputFormat.sampleRate, "channels": Int(outputFormat.channelCount),
                "requestedPeriod": requestedPeriod, "requestedRate": requestedRate,
                "hardwareAcceleration": "unknown"]
    }

    func stop() {
        load?.cancel()
        load = nil
        reading = nil
        if active {
            active = false
            silence()
            report(["stopped": metrics()])
            do { try session.setActive(false, options: .notifyOthersOnDeactivation) }
            catch { report(["deactivationError": (error as NSError).code]) }
        }
        if let priorCategory {
            do {
                try session.setCategory(priorCategory, mode: priorMode, options: priorOptions)
                if requestedPeriod > 0 && priorPeriod > 0 { try session.setPreferredIOBufferDuration(priorPeriod) }
                if requestedRate > 0 && priorRate > 0 { try session.setPreferredSampleRate(priorRate) }
            } catch { report(["restoreError": (error as NSError).code]) }
            self.priorCategory = nil
        }
    }

    func send(_ event: Message, triggered: Double? = nil) {
        guard active else { return }
        let start = CACurrentMediaTime()
        if suspended, let mix = event["mix"] as? [String: Bool], mix.values.contains(true) {
            do {
                try engine.start()
                suspended = false
                report(["resumeMS": (CACurrentMediaTime() - start) * 1000])
            } catch { return failure("resume", nil) }
        }
        let audio = DuoRead(output.mixer)
        guard audio.capacityFailures == 0 else { return failure("capacity", nil) }
        if let time = event["audioClock"] as? Double {
            frames += 1
            lastClock = event["soundTime"] as? Double ?? time
            lastPresentation = event["soundPresented"] as? Double ?? 0
        } else if event["place"] != nil {
            lastPresentation = 0
            lastClock = 0
        }
        let clock = Double(audio.frames) / 44100
        guard let result = plan.invokeMethod("send", withArguments: [event, clock, available, triggered ?? start]),
              js.exception == nil, let context = result.context?.jsGlobalContextRef, let value = result.jsValueRef,
              JSValueGetTypedArrayType(context, value, nil) == kJSTypedArrayTypeFloat64Array,
              let object = JSValueToObject(context, value, nil) else { return failure("program", nil) }
        let count = JSObjectGetTypedArrayLength(context, object, nil)
        guard count > 0, count <= 2049, JSObjectGetTypedArrayByteOffset(context, object, nil) == 0,
              JSObjectGetTypedArrayByteLength(context, object, nil) == count * 8,
              let address = JSObjectGetTypedArrayBytesPtr(context, object, nil) else { return failure("packet", nil) }
        let mask = withExtendedLifetime(result) {
            DuoSubmit(output.mixer, address.assumingMemoryBound(to: Double.self), Int32(count), CACurrentMediaTime(), lastPresentation)
        }
        guard mask >= 0 else { return failure("schedule", nil) }
        commands += (count - 1) / 16
        sends += 1
        let elapsed = (CACurrentMediaTime() - start) * 1000
        bridgeMS += elapsed
        longestMS = max(longestMS, elapsed)
        if requested != Int(mask) {
            let hits = Int(mask) & ~requested & available
            cacheHits += hits.nonzeroBitCount
            for id in reels.indices where hits & (1 << id) != 0 { touch(id) }
            requested = Int(mask)
        }
        pump()
    }

    private func touch(_ id: Int) {
        recent.removeAll { $0 == id }
        recent.append(id)
    }

    private func channel(_ id: Int) -> String {
        id == 0 ? "sounds" : id <= 8 ? "ambience" : "music"
    }

    private var bytes: Int { output.buffers.values.reduce(0) { $0 + $1.bytes } }

    private func releaseIdleAudio() {
        conserveMemory = true
        let before = bytes
        _ = trim()
        report(["releasedPCMBytes": before - bytes, "retainedPCMBytes": bytes])
    }

    private func trim(reserving next: Int? = nil) -> Bool {
        let reserve = next.map { (reels[$0].frames + 4096) * reels[$0].channels * 4 } ?? 0
        let limit = 180 * 1024 * 1024
        for id in recent where requested & (1 << id) == 0 {
            if !conserveMemory && id == 0 { continue }
            if !conserveMemory && bytes + reserve <= limit {
                if pcmReuse || reuse { return true }
                let group = channel(id)
                let same = recent.filter { channel($0) == group }.count
                if same + (next.map { channel($0) == group } == true ? 1 : 0) <= 2 { continue }
            }
            if output.evict(id) {
                available &= ~(1 << id)
                recent.removeAll { $0 == id }
            }
        }
        return bytes + reserve <= limit
    }

    private func pump() {
        let missing = requested & ~available
        guard active, reading == nil, missing != 0 else { return }
        let id = missing.trailingZeroBitCount
        guard trim(reserving: id) else { return }
        reading = id
        let reel = reels[id]
        reads += 1
        load = Task(priority: .utility) { [weak self] in
            do {
                let samples = try await DuoDecoder.shared.read(reel)
                guard let self, !Task.isCancelled, self.active, self.reading == id else { return }
                self.peakBytes = max(self.peakBytes, self.bytes + samples.bytes)
                self.report(["decoded": id, "delayFrames": samples.delay, "frames": Int(samples.pcm.frameLength),
                             "verifyMS": samples.verificationMS, "decodeMS": samples.decodeMS, "bytes": samples.bytes])
                if self.requested & (1 << id) != 0 {
                    try self.output.bind(samples, id: id)
                    self.available |= 1 << id
                    self.touch(id)
                }
                self.reading = nil
                self.load = nil
                self.send([:])
            } catch {
                guard let self, !Task.isCancelled, self.active else { return }
                self.reading = nil
                self.load = nil
                if self.requested & (1 << id) != 0 {
                    self.report(["decodeFailure": id, "code": (error as NSError).code])
                    self.failure("recording", self.channel(id))
                }
                self.pump()
            }
        }
    }

    func metrics() -> Message {
        if let limit = memoryTrial, active, !conserveMemory, reads >= limit, reading == nil {
            releaseIdleAudio()
        }
        if active {
            _ = trim()
            pump()
        }
        var rendered = [[UInt64]]()
        var cost = DuoCost()
        while DuoTakeCost(output.mixer, &cost) {
            rendered.append([cost.ordinal, cost.elapsed, cost.whole, UInt64(cost.frames), UInt64(cost.voices), UInt64(cost.commands), UInt64(cost.fresh)])
        }
        let total = DuoRead(output.mixer)
        var starts = [Message]()
        var marker = DuoMarker()
        while DuoNext(output.mixer, &marker) {
            var entry: Message = ["voice": marker.voice, "reel": marker.reel, "first": marker.first,
                                  "lateFrames": marker.late, "submitted": marker.submitted]
            if marker.host != 0 {
                let render = AVAudioTime.seconds(forHostTime: marker.host) + Double(marker.offset) / 44100
                entry["render"] = render
                entry["submitToRenderMS"] = (render - marker.submitted) * 1000
                if marker.triggered > 0 {
                    entry["triggered"] = marker.triggered
                    entry["triggerToRenderMS"] = (render - marker.triggered) * 1000
                }
                if marker.presented > 0 && (1...8).contains(marker.reel) {
                    entry["presented"] = marker.presented
                    entry["presentToRenderMS"] = (render - marker.presented) * 1000
                }
            }
            starts.append(entry)
        }
        let data: Message = [
            "timings": rendered, "blocks": total.blocks, "idleBlocks": total.idleBlocks, "sourceFrames": total.frames, "lastBlock": total.lastBlock,
            "starts": total.starts, "voices": total.voices, "capacityFailures": total.capacityFailures,
            "sampleDiscontinuities": total.discontinuities, "lostMarkers": total.lostMarkers,
            "queueHighWater": total.highWater, "markers": starts, "presentation": lastPresentation, "sceneTime": lastClock,
            "calls": sends, "commands": commands, "presentations": frames, "bridgeMS": bridgeMS, "longestMS": longestMS,
            "conserve": conserveMemory, "reuse": reuse, "k5PcmReuse": pcmReuse, "reads": reads, "cacheHits": cacheHits, "cached": recent, "pcmBytes": bytes, "peakPCMBytes": peakBytes,
            "requested": requested, "available": available, "running": engine.isRunning,
            "suspended": suspended, "generation": generation
        ]
        frames = 0
        bridgeMS = 0
        longestMS = 0
        sends = 0
        commands = 0
        return data
    }
}
#endif
