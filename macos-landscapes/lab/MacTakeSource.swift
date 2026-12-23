import AVFoundation
import CoreVideo
import Foundation
import QuartzCore

struct MacTakeDetections: Sendable {
    var times = [Double]()
    var found = 0
    var errors = 0

    mutating func record(faces: Int, ms: Double) {
        times.append(ms)
        if faces > 0 { found += 1 }
    }
}

struct MacTakeReport: Sendable {
    let clock: MacTakeClock
    let elapsed: Double
    let size: [Int]
    let nominalHz: Double
    let sourceCadence: [String: Double]
    let pacedCadence: [String: Double]
    let processing: [Double]
    let decode: [Double]
    let lateness: [Double]
    let detections: MacTakeDetections
    let motionFrames: Int
}

actor MacTakeSource {
    private let processor = MacFrameProcessor()
    nonisolated var unownedExecutor: UnownedSerialExecutor { processor.unownedExecutor }
    private var reader: AVAssetReader?
    private var output: AVAssetReaderTrackOutput?
    private var durations = MacTakeDurations()
    private var timer: (any DispatchSourceTimer)?
    private var startPTS = CMTime.invalid
    private var size = CGSize.zero
    private var nominalHz = 0.0
    private var pictures = [CVReadOnlyPixelBuffer]()
    private var clock = MacTakeClock()
    private var sourceCadence = CaptureCadence()
    private var pacedCadence = CaptureCadence()
    private var processing = [Double]()
    private var decode = [Double]()
    private var lateness = [Double]()
    private var motionFrames = 0
    private var receive: (@MainActor @Sendable (MacCameraFrame) -> Void)?
    private var finished: (@MainActor @Sendable (MacTakeReport) -> Void)?
    private var failed: (@MainActor @Sendable (String) -> Void)?

    nonisolated func start(receive: @escaping @MainActor @Sendable (MacCameraFrame) -> Void,
                           finished: @escaping @MainActor @Sendable (MacTakeReport) -> Void,
                           failed: @escaping @MainActor @Sendable (String) -> Void) {
        processor.queue.async { [self] in
            assumeIsolated { $0.begin(receive: receive, finished: finished, failed: failed) }
        }
    }

    private func begin(receive: @escaping @MainActor @Sendable (MacCameraFrame) -> Void,
                       finished: @escaping @MainActor @Sendable (MacTakeReport) -> Void,
                       failed: @escaping @MainActor @Sendable (String) -> Void) {
        self.receive = receive
        self.finished = finished
        self.failed = failed
        do {
            try open(ProcessInfo.processInfo.environment)
            let timer = DispatchSource.makeTimerSource(flags: .strict, queue: processor.queue)
            timer.setEventHandler { [weak self] in self?.assumeIsolated { $0.advance() } }
            self.timer = timer
            timer.activate()
            advance()
        } catch { abort(error) }
    }

    nonisolated func stop() {
        processor.queue.async { [self] in
            assumeIsolated { $0.close() }
        }
    }

    private func close() {
        timer?.cancel()
        timer = nil
        if reader?.status == .reading { reader?.cancelReading() }
        reader = nil
        output = nil
        durations = MacTakeDurations()
        pictures.removeAll()
        receive = nil
        finished = nil
        failed = nil
        processor.reset()
    }

    private func abort(_ error: any Error) {
        let reason = (error as? TakeError ?? .reader).rawValue
        if let failed { DispatchQueue.main.async { failed(reason) } }
        close()
    }

    private func open(_ config: [String: String]) throws {
        guard let path = config["AAC_MAC_TAKE"], path.hasPrefix("/"), !path.hasPrefix("//"),
              let expected = Double(config["LANDSCAPE_SECONDS"] ?? "") else { throw TakeError.location }
        let url = URL(fileURLWithPath: path, isDirectory: false).resolvingSymlinksInPath()
        let info = try url.resourceValues(forKeys: [.volumeIsLocalKey, .isRegularFileKey, .isUbiquitousItemKey])
        guard info.volumeIsLocal == true, info.isRegularFile == true, info.isUbiquitousItem != true else {
            throw TakeError.location
        }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        guard let prefix = try file.read(upToCount: 8), prefix.count == 8,
              prefix.suffix(4).elementsEqual("ftyp".utf8) else { throw TakeError.format }
        let asset = AVURLAsset(url: url, options: [
            AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue,
            AVURLAssetPreferPreciseDurationAndTimingKey: true
        ])
        let tracks = asset.tracks(withMediaType: .video)
        guard tracks.count == 1, asset.tracks(withMediaType: .audio).isEmpty,
              !asset.hasProtectedContent, let track = tracks.first, track.isEnabled,
              track.preferredTransform.isIdentity, track.naturalSize.width >= 128,
              track.naturalSize.height >= 128 else { throw TakeError.format }
        let range = track.timeRange
        guard range.start.isNumeric, range.duration.isNumeric, track.naturalTimeScale > 0,
              MacTakeBegin(&clock, range.duration.seconds, expected, 0.5 / Double(track.naturalTimeScale)) else {
            throw TakeError.duration
        }
        size = track.naturalSize
        nominalHz = Double(track.nominalFrameRate)
        guard nominalHz.isFinite, nominalHz > 0 else { throw TakeError.format }
        startPTS = range.start
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        ])
        output.alwaysCopiesSampleData = false
        guard reader.canAdd(output) else { throw TakeError.reader }
        reader.add(output)
        guard reader.startReading() else { throw TakeError.reader }
        self.reader = reader
        self.output = output
    }

    private func read() throws {
        guard let reader, let output else { throw TakeError.reader }
        let began = CACurrentMediaTime()
        guard let sample = output.copyNextSampleBuffer() else {
            guard durations.complete(clock.decoded), MacTakeEnd(&clock, reader.status == .completed) else { throw TakeError.eof }
            return
        }
        decode.append((CACurrentMediaTime() - began) * 1000)
        let pts = CMSampleBufferGetPresentationTimeStamp(sample)
        let time = CMTimeSubtract(pts, startPTS)
        let duration = try durations.resolve(CMSampleBufferGetDuration(sample), at: pts, index: clock.decoded) {
            try MacTakeDurations.read(asset: reader.asset, track: output.track)
        }
        guard CMSampleBufferDataIsReady(sample), CMSampleBufferGetNumSamples(sample) == 1,
              let picture = CVReadOnlyPixelBuffer(of: sample),
              CGFloat(picture.size.width) == size.width, CGFloat(picture.size.height) == size.height,
              picture.pixelFormatType.rawValue == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
              time.isNumeric, duration.isNumeric,
              MacTakeAppend(&clock, time.seconds, duration.seconds) else { throw TakeError.sample }
        sourceCadence.receive(time.seconds)
        pictures.append(picture)
    }

    private func advance() {
        guard let timer, let receive, let finished else { return }
        do {
            while true {
                let now = CACurrentMediaTime()
                let action = MacTakeAdvance(&clock, now)
                if action.read {
                    try autoreleasepool { try read() }
                } else if action.delay > 0 {
                    timer.schedule(deadline: .now() + action.delay, leeway: .nanoseconds(0))
                    return
                } else if action.finish {
                    timer.cancel()
                    processor.drain { [self] detections in
                        assumeIsolated { $0.report(detections, at: now, to: finished) }
                    }
                    return
                } else {
                    guard action.skip || action.pace, !pictures.isEmpty else { throw TakeError.clock }
                    let picture = pictures.removeFirst()
                    if action.skip { continue }
                    pacedCadence.receive(now)
                    lateness.append((now - action.due) * 1000)
                    processor.submit(picture, at: action.due, fieldOfView: MacFace.assumedFieldOfView) { [weak self] frame in
                        self?.assumeIsolated { $0.pass(frame, to: receive) }
                    }
                    DispatchQueue.main.async { [weak self] in
                        self?.processor.queue.async { [weak self] in self?.assumeIsolated { $0.advance() } }
                    }
                    if !clock.eof { try autoreleasepool { try read() } }
                    return
                }
            }
        } catch { abort(error) }
    }

    private func pass(_ frame: MacCameraFrame, to receive: @escaping @MainActor @Sendable (MacCameraFrame) -> Void) {
        guard timer != nil else { return }
        processing.append(frame.trackingMs)
        if frame.flow != nil { motionFrames += 1 }
        DispatchQueue.main.async { receive(frame) }
    }

    private func report(_ detections: MacTakeDetections, at now: Double,
                        to finished: @escaping @MainActor @Sendable (MacTakeReport) -> Void) {
        guard timer != nil else { return }
        let report = MacTakeReport(clock: clock, elapsed: now - clock.origin,
                                   size: [Int(size.width), Int(size.height)], nominalHz: nominalHz,
                                   sourceCadence: sourceCadence.take(), pacedCadence: pacedCadence.take(),
                                   processing: processing.sorted(), decode: decode.sorted(), lateness: lateness.sorted(),
                                   detections: detections, motionFrames: motionFrames)
        close()
        DispatchQueue.main.async { finished(report) }
    }
}
